use crate::pack::{Resolved, Values};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub const VIDEO_TITLE: &str = "Recommended Video Settings";
pub const VIDEO_TEXT: &str = "Sets the quality options in your video.txt to the game's lowest: no ambient occlusion, bloom, anti-aliasing, upscaler, depth of field or motion blur, low shadows, fog, textures and shaders, and the render scale to 100%. Resolution and window mode stay as they are.";

fn tokens(line: &str) -> Result<Vec<&str>> {
    let mut result = Vec::new();
    let mut rest = line.trim_start_matches('\u{feff}').trim_start();
    while !rest.is_empty() && !rest.starts_with("//") {
        let end = match rest.as_bytes()[0] {
            b'{' | b'}' => 1,
            b'"' => {
                let mut chars = rest.char_indices().skip(1);
                loop {
                    let (i, ch) = chars.next().context("Unterminated quote in settings")?;
                    match ch {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break i + 1,
                        _ => (),
                    }
                }
            }
            _ => rest
                .char_indices()
                .find(|(i, c)| {
                    c.is_whitespace()
                        || matches!(c, '{' | '}' | '"')
                        || rest[*i..].starts_with("//")
                })
                .map_or(rest.len(), |(i, _)| i),
        };
        result.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    Ok(result)
}

fn block(text: &str, key: &str) -> Result<Option<Range<usize>>> {
    let mut depth = 0usize;
    let mut offset = 0;
    let mut waiting = false;
    let mut opened = None;
    let mut found = None;
    for line in text.split_inclusive('\n') {
        let fields = tokens(line)?;
        for (i, word) in fields.iter().enumerate() {
            if waiting {
                ensure!(
                    *word == "{" && i + 1 == fields.len(),
                    "Cannot safely read the {key} block"
                );
                opened = Some((offset + line.len(), depth));
                waiting = false;
            }
            match *word {
                "{" => depth += 1,
                "}" => {
                    depth = depth
                        .checked_sub(1)
                        .context("Unexpected closing brace in settings")?;
                    if let Some((start, level)) = opened
                        && level == depth
                    {
                        ensure!(i == 0, "Unexpected text at end of {key}");
                        found = Some(start..offset);
                        opened = None;
                    }
                }
                name if name.trim_matches('"').eq_ignore_ascii_case(key)
                    && (i == 0 || fields.get(i + 1) == Some(&"{")) =>
                {
                    ensure!(
                        i == 0 && opened.is_none() && found.is_none(),
                        "Ambiguous {key} block"
                    );
                    waiting = true;
                }
                _ => (),
            }
        }
        offset += line.len();
    }
    ensure!(
        depth == 0 && !waiting && opened.is_none(),
        "Unclosed or invalid block while reading {key}"
    );
    Ok(found)
}

fn key(line: &str) -> Option<String> {
    let words = tokens(line).ok()?;
    Some(
        format!(
            "{} {}",
            words.first()?.trim_matches('"'),
            words.get(1)?.trim_matches('"')
        )
        .replace('\\', "/")
        .to_lowercase(),
    )
}

fn keep_search_paths(expected: &mut String, current: &str) -> Result<()> {
    let target = block(expected, "SearchPaths")?.context("Missing SearchPaths in gameinfo.gi")?;
    let desired = &expected[target.clone()];
    ensure!(
        desired
            .lines()
            .filter_map(key)
            .any(|k| k == "game citadel/addons"),
        "No addons search path"
    );
    let Some(range) = block(current, "SearchPaths")? else {
        return Ok(());
    };
    let mut body = current[range].to_string();
    let have: Vec<_> = body.lines().filter_map(key).collect();
    let missing: String = desired
        .split_inclusive('\n')
        .filter(|l| key(l).is_some_and(|k| !have.contains(&k)))
        .collect();
    let pos = body
        .split_inclusive('\n')
        .take_while(|l| key(l).as_deref() != Some("game citadel"))
        .map(str::len)
        .sum();
    body.insert_str(pos, &missing);
    expected.replace_range(target, &body);
    Ok(())
}

static PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^([ \t]*)(//[ \t]*)?("([^"]+)"[ \t]+)"([^"]*)"(.*)$"#).unwrap());

fn rewrite(text: &str, on: &Values, off: &Values, video: bool) -> Result<String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut rest = on.clone();
    let mut disabled = off.clone();
    let mut out = String::new();
    let mut depth = 0;
    for line in text.lines() {
        let nested = depth != 0;
        for field in tokens(line)? {
            match field {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => (),
            }
        }
        if !nested
            && depth == 0
            && let Some(c) = PAIR.captures(line)
        {
            let k = if video {
                c[4].to_ascii_lowercase()
            } else {
                c[4].to_owned()
            };
            if let Some(v) = rest.remove(&k) {
                out.push_str(&format!("{}{}\"{}\"{}", &c[1], &c[3], v, &c[6]));
            } else if disabled.remove(&k).is_some() && c.get(2).is_none() {
                out.push_str(&format!("{}// {}", &c[1], line.trim_start()));
            } else {
                out.push_str(line);
            }
        } else {
            out.push_str(line);
        }
        out.push_str(eol);
    }
    let mut add = String::new();
    if !video && (!rest.is_empty() || !disabled.is_empty()) {
        add.push_str(&format!("\t\t// CompLock Pack Builder{eol}"));
    }
    let indent = if video { "\t" } else { "\t\t" };
    for (k, v) in rest {
        add.push_str(&format!("{indent}\"{k}\" \"{v}\"{eol}"));
    }
    for (k, v) in disabled {
        add.push_str(&format!("{indent}// \"{k}\" \"{v}\"{eol}"));
    }
    Ok(if video {
        out + &add
    } else if add.is_empty() {
        out
    } else {
        add + eol + &out
    })
}

pub fn gameinfo(template: &str, r: &Resolved, current: &str) -> Result<String> {
    let mut text = template.to_owned();
    let range = block(template, "ConVars")?.context("Missing ConVars in gameinfo.gi")?;
    let body = rewrite(&text[range.clone()], &r.lines, &r.off, false)?;
    text.replace_range(range, &body);
    keep_search_paths(&mut text, current)?;
    Ok(text)
}

pub fn user_video(gi: &str) -> bool {
    gi.lines()
        .filter_map(key)
        .any(|k| k == "usersettingspathid usrlocal")
}

pub fn video(text: &str) -> Result<String> {
    let range = match (block(text, "video.cfg")?, block(text, "VideoConfig")?) {
        (Some(range), None) | (None, Some(range)) => range,
        (None, None) => anyhow::bail!("Missing video.cfg or VideoConfig block"),
        (Some(_), Some(_)) => anyhow::bail!("Multiple video settings blocks"),
    };
    let settings = [
        ("r_citadel_ssao_quality", "0"),
        ("r_effects_bloom", "false"),
        ("r_post_bloom", "false"),
        ("r_citadel_antialiasing", "0"),
        ("r_citadel_upscaling", "0"),
        ("r_depth_of_field", "false"),
        ("r_citadel_shader_quality", "0"),
        ("r_arealights", "false"),
        ("r_texture_stream_mip_bias", "2"),
        ("r_dashboard_render_quality", "0"),
        ("shaderquality", "0"),
        ("r_citadel_fog_quality", "0"),
        ("r_citadel_motion_blur", "0"),
        ("r_citadel_shadow_quality", "0"),
        ("useadvanced", "1"),
        ("mat_viewportscale", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (format!("setting.{k}"), v.to_owned()))
    .collect();
    let body = rewrite(&text[range.clone()], &settings, &Values::new(), true)?;
    let mut updated = text.to_owned();
    updated.replace_range(range, &body);
    Ok(updated)
}
