use std::{env, error::Error, path::PathBuf, time::SystemTime};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=assets/jacaplan.rc");
    println!("cargo:rerun-if-changed=assets/jacaplan.ico");

    let target = env::var("TARGET")?;
    if env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
        return Ok(());
    }
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let timestamp = match env::var("SOURCE_DATE_EPOCH") {
        Ok(seconds) => seconds.parse::<u64>()?,
        Err(_) => SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_secs(),
    };
    println!("cargo:rustc-env=JACAPLAN_BUILD_TIMESTAMP={timestamp}");
    println!("cargo:rustc-env=JACAPLAN_TARGET={target}");
    if target.ends_with("-apple-darwin") {
        println!("cargo:rerun-if-changed=src/macos_quit.m");
        cc::Build::new()
            .file("src/macos_quit.m")
            .compile("jacaplan_macos_quit");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
    if !target.ends_with("-windows-msvc") {
        return Ok(());
    }

    let compiler = cc::windows_registry::find_tool(&target, "rc.exe")
        .ok_or("Install the Windows SDK to embed the JacaPlan icon.")?;
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("Missing build output directory")?)
        .join("jacaplan.res");
    let result = compiler
        .to_command()
        .arg("/nologo")
        .arg("/fo")
        .arg(&output)
        .arg("assets/jacaplan.rc")
        .status()?;
    if !result.success() {
        return Err("The Windows SDK could not embed the JacaPlan icon.".into());
    }
    println!("cargo:rustc-link-arg-bin=jacaplan={}", output.display());
    Ok(())
}
