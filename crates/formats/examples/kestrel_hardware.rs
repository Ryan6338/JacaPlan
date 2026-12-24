use std::path::PathBuf;

#[path = "../tests/support/kestrel_hardware.rs"]
mod kestrel;

fn main() -> anyhow::Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(kestrel::PROJECT_FILE));
    jacaplan_formats::save_native(&path, &kestrel::fixture())?;
    Ok(())
}
