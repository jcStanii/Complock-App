use crate::pack::{Pack, Part, SITE};
use anyhow::{Context, Result, bail, ensure};
use flate2::read::DeflateDecoder;
use reqwest::{StatusCode, blocking::Client, header};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    time::Duration,
};
use tempfile::NamedTempFile;

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent("CompLock-Rust/0.1")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()?)
}

fn receive(
    client: &Client,
    url: &str,
    dest: &mut fs::File,
    budget: u64,
    base: u64,
    progress: &mut impl FnMut(u64),
) -> Result<u64> {
    let mut offset = 0;
    let mut last = anyhow::anyhow!("Empty download");
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(250 * attempt));
        }
        let mut req = client.get(url);
        if offset > 0 {
            req = req.header(header::RANGE, format!("bytes={offset}-"));
        }
        let mut response = match req.send() {
            Ok(r) => r,
            Err(e) => {
                last = e.into();
                continue;
            }
        };
        match response.status() {
            StatusCode::OK => {
                if offset > 0 {
                    dest.set_len(base)?;
                    dest.seek(io::SeekFrom::Start(base))?;
                    offset = 0;
                }
            }
            StatusCode::PARTIAL_CONTENT if offset > 0 => {
                let range = response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .context("Missing Content-Range")?
                    .to_str()?;
                ensure!(
                    range.starts_with(&format!("bytes {offset}-")),
                    "Unexpected resume position"
                );
            }
            code if code.is_server_error() => {
                last = anyhow::anyhow!("HTTP {code}");
                continue;
            }
            code => bail!("HTTP {code} for {url}"),
        }
        let expected = response.content_length().map(|n| n.saturating_add(offset));
        ensure!(
            expected.is_none_or(|v| v <= budget),
            "Compressed size exceeds the manifest"
        );
        let mut buf = [0; 65536];
        loop {
            match response.read(&mut buf) {
                Ok(0) if offset > 0 && expected.is_none_or(|n| offset == n) => return Ok(offset),
                Ok(0) => {
                    last = anyhow::anyhow!("Truncated response");
                    break;
                }
                Ok(n) => {
                    offset += n as u64;
                    ensure!(offset <= budget, "Archive exceeds declared size");
                    dest.write_all(&buf[..n])?;
                    progress(base + offset);
                }
                Err(e) => {
                    last = e.into();
                    break;
                }
            }
        }
    }
    Err(last.context("Download interrupted"))
}

pub fn download(
    client: &Client,
    p: &Part,
    out: &mut fs::File,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut compressed = tempfile::tempfile()?;
    let mut n = 0;
    for path in p.urls() {
        n += receive(
            client,
            &format!("{SITE}{path}"),
            &mut compressed,
            p.csize - n,
            n,
            &mut progress,
        )?;
    }
    ensure!(n == p.csize, "Incorrect compressed length for {}", p.name);
    compressed.rewind()?;
    unpack(p, compressed, out)
}

fn unpack(p: &Part, src: impl Read, mut out: impl Write) -> Result<()> {
    let digest = hash_archive(p, src, &mut out)?;
    ensure!(
        digest.eq_ignore_ascii_case(&p.sha256),
        "{} failed SHA-256 verification. No game files changed.",
        p.name
    );
    Ok(())
}

fn hash_archive(p: &Part, src: impl Read, mut out: impl Write) -> Result<String> {
    let mut decoder = DeflateDecoder::new(src);
    let mut sha = Sha256::new();
    let mut crc = crc32fast::Hasher::new();
    let mut magic = Vec::new();
    let mut size = 0;
    let mut buf = [0; 65536];
    loop {
        let n = decoder.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= p.size, "Expanded file exceeds declared size");
        magic.extend_from_slice(&buf[..n.min(4 - magic.len())]);
        sha.update(&buf[..n]);
        crc.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    ensure!(
        !p.name.ends_with("_dir.vpk") || magic == 0x55aa1234u32.to_le_bytes(),
        "Invalid VPK header"
    );
    ensure!(
        size == p.size && decoder.total_in() == p.csize && crc.finalize() == p.crc,
        "{} failed verification. No game files changed.",
        p.name
    );
    Ok(format!("{:x}", sha.finalize()))
}

fn local_archive(root: &std::path::Path, p: &Part) -> Result<fs::File> {
    let mut compressed = tempfile::tempfile()?;
    let mut size = 0;
    for rel in p.urls() {
        ensure!(
            crate::pack::safe_path(rel) && rel.starts_with("/dl/pack/"),
            "Invalid asset path"
        );
        let path = root
            .join(&rel[1..])
            .canonicalize()
            .with_context(|| format!("Missing {rel}"))?;
        ensure!(path.starts_with(root), "Asset outside publish directory");
        let file = fs::File::open(&path)?;
        size += file.metadata()?.len();
        ensure!(size <= p.csize, "{} exceeds compressed size", p.name);
        io::copy(&mut file.take(p.csize), &mut compressed)?;
    }
    ensure!(size == p.csize, "Incorrect compressed size for {}", p.name);
    compressed.rewind()?;

    Ok(compressed)
}

pub fn prepare_feed(input: &std::path::Path, root: &std::path::Path) -> Result<()> {
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(input)?)?;
    let root = root.canonicalize()?;
    for file in data["files"]
        .as_object_mut()
        .context("Missing files")?
        .values_mut()
    {
        for part in file["parts"].as_array_mut().context("Missing parts")? {
            let prior = part
                .get("sha256")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            part["sha256"] = "".into();
            let p: Part = serde_json::from_value(part.clone())?;
            ensure!(
                (1..=2_147_483_648).contains(&p.size) && (1..=2_147_483_648).contains(&p.csize),
                "Bad archive sizes"
            );
            let compressed = local_archive(&root, &p)?;
            let digest = hash_archive(&p, compressed, io::sink())?;
            ensure!(
                prior.is_none_or(|h| h.eq_ignore_ascii_case(&digest)),
                "Stale hash on {}",
                p.name
            );
            part["sha256"] = digest.into();
        }
    }
    let json = serde_json::to_string_pretty(&data)?;
    Pack::parse(&json)?;
    let mut tmp = NamedTempFile::new_in(&root)?;
    writeln!(tmp, "{json}")?;
    tmp.persist(root.join("pack-data.json"))?;
    Ok(())
}
