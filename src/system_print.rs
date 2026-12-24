#[cfg(any(target_os = "macos", test))]
pub(crate) mod macos;

#[cfg(target_os = "linux")]
pub(crate) fn print_pdf(
    pdf: &[u8],
    name: &str,
    setup: jacaplan_core::report::ReportPageSetup,
) -> anyhow::Result<bool> {
    use ashpd::desktop::{
        ResponseError,
        print::{Orientation, PageSetup, PrintProxy, Settings},
    };
    use jacaplan_core::report::ReportOrientation;
    use std::io::{Seek, Write};

    let mut file = tempfile::tempfile()?;
    file.write_all(pdf)?;
    file.rewind()?;
    let orientation = match setup.orientation {
        ReportOrientation::Portrait => Orientation::Portrait,
        ReportOrientation::Landscape => Orientation::Landscape,
    };
    let portrait = jacaplan_core::report::ReportPageSetup {
        orientation: ReportOrientation::Portrait,
        ..setup
    };
    let [width, height] = portrait
        .size()
        .map(|points| f64::from(points) * 25.4 / 72.0);
    let page = PageSetup::default()
        .name(setup.paper.label())
        .display_name(setup.paper.label())
        .orientation(orientation)
        .width(width)
        .height(height);

    let result = futures_lite::future::block_on(async {
        let proxy = PrintProxy::new().await?;
        let selection = proxy
            .prepare_print(None, name, Settings::default(), page, None, true)
            .await?
            .response()?;
        proxy
            .print(None, name, &file, Some(selection.token), true)
            .await?
            .response()
    });
    match result {
        Ok(()) => Ok(true),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn print_pdf(
    pdf: &[u8],
    name: &str,
    setup: jacaplan_core::report::ReportPageSetup,
) -> anyhow::Result<bool> {
    use anyhow::{Context, bail};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use jacaplan_core::report::{ReportOrientation, ReportPaper};
    use std::{io::Write, os::windows::process::CommandExt, path::PathBuf, process::Command};

    let mut file = tempfile::Builder::new()
        .prefix("jacaplan-")
        .suffix(".pdf")
        .tempfile()?;
    file.write_all(pdf)?;
    let path = file.into_temp_path();
    let powershell = PathBuf::from(
        std::env::var_os("SystemRoot").context("Windows system folder is unavailable")?,
    )
    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let program = include_str!("system_print/windows.ps1");
    let encoded = STANDARD.encode(
        program
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let paper = match setup.paper {
        ReportPaper::A4 => "A4",
        ReportPaper::Letter => "Letter",
        ReportPaper::Legal => "Legal",
        ReportPaper::A3 => "A3",
    };
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let result = Command::new(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-EncodedCommand",
            &encoded,
        ])
        .env("JACAPLAN_PRINT_PDF", path.as_os_str())
        .env("JACAPLAN_PRINT_NAME", name)
        .env("JACAPLAN_PRINT_PAPER", paper)
        .env(
            "JACAPLAN_PRINT_LANDSCAPE",
            if setup.orientation == ReportOrientation::Landscape {
                "1"
            } else {
                "0"
            },
        )
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("Could not open the Windows print dialog")?;
    match result.status.code() {
        Some(0) => Ok(true),
        Some(2) => Ok(false),
        _ => {
            let details = String::from_utf8_lossy(&result.stderr);
            if details.trim().is_empty() {
                bail!("The Windows print service exited with {}", result.status);
            }
            bail!("{}", details.trim());
        }
    }
}
