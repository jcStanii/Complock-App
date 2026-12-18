use time::{OffsetDateTime, macros::format_description};

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/release-epoch.txt");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let seconds = std::env::var("SOURCE_DATE_EPOCH")
        .unwrap_or_else(|_| include_str!("assets/release-epoch.txt").trim().to_owned());
    let day = OffsetDateTime::from_unix_timestamp(seconds.parse().expect("invalid release epoch"))
        .expect("release date out of range")
        .format(format_description!(
            "[day padding:none] [month repr:short] [year]"
        ))
        .unwrap();
    println!("cargo:rustc-env=BUILD_DATE={day}");
    if cfg!(windows) && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg=/Brepro");
        }
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .compile()
            .unwrap();
    }
}
