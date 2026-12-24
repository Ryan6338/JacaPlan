use super::{Direction, PickerChoice};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
};
use windows::Win32::{
    Foundation::{ERROR_CANCELLED, HWND},
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    },
    UI::Shell::{
        Common::COMDLG_FILTERSPEC, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
        FDEOR_DEFAULT, FDESVR_DEFAULT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
        FOS_PATHMUSTEXIST, FileOpenDialog, FileSaveDialog, IFileDialog, IFileDialogControlEvents,
        IFileDialogControlEvents_Impl, IFileDialogCustomize, IFileDialogEvents,
        IFileDialogEvents_Impl, IShellItem, SIGDN_FILESYSPATH,
    },
};
use windows_core::{BOOL, HRESULT, Interface, Ref, Result, implement, w};

const CONFIGURE: u32 = 1001;
const CANCELLED: HRESULT = HRESULT::from_win32(ERROR_CANCELLED.0);

pub(super) fn choose(
    frame: Option<&eframe::Frame>,
    direction: Direction,
) -> Result<Option<PickerChoice>> {
    let owner = frame.and_then(|frame| match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    });
    // The dialog lives on this UI thread and is released before COM is uninitialized.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let _apartment = Apartment;
        let class = match direction {
            Direction::Import => FileOpenDialog,
            Direction::Export => FileSaveDialog,
        };
        let dialog: IFileDialog = CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | match direction {
                    Direction::Import => FOS_FILEMUSTEXIST,
                    Direction::Export => FOS_OVERWRITEPROMPT,
                },
        )?;
        match direction {
            Direction::Import => {
                dialog.SetTitle(w!("Import Spreadsheet"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Workbook or CSV"),
                    pszSpec: w!("*.xlsx;*.csv"),
                }])?;
            }
            Direction::Export => {
                dialog.SetTitle(w!("Export Spreadsheet"))?;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Workbook (.xlsx)"),
                        pszSpec: w!("*.xlsx"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("CSV"),
                        pszSpec: w!("*.csv"),
                    },
                ])?;
                dialog.SetDefaultExtension(w!("xlsx"))?;
                dialog.SetFileName(w!("Plan.xlsx"))?;
            }
        }
        let controls: IFileDialogCustomize = dialog.cast()?;
        controls.AddPushButton(CONFIGURE, w!("Configure"))?;
        let configure = Rc::new(Cell::new(false));
        let selection = Rc::new(RefCell::new(None));
        let events: IFileDialogEvents = DialogEvents {
            configure: Rc::clone(&configure),
            selection: Rc::clone(&selection),
            direction,
        }
        .into();
        let cookie = dialog.Advise(&events)?;
        let shown = dialog.Show(owner);
        dialog.Unadvise(cookie)?;
        if configure.get() {
            return Ok(Some(PickerChoice::Configure(selection.take())));
        }
        match shown {
            Ok(()) => Ok(Some(PickerChoice::Selected(shell_path(
                &dialog.GetResult()?,
            )?))),
            Err(error) if error.code() == CANCELLED => Ok(None),
            Err(error) => Err(error),
        }
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // The matching CoInitializeEx call succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

fn shell_path(item: &IShellItem) -> Result<PathBuf> {
    // The shell returns a null-terminated path allocated with the COM allocator.
    unsafe {
        let text = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(OsString::from_wide(text.as_wide()));
        CoTaskMemFree(Some(text.0.cast()));
        Ok(path)
    }
}

#[implement(IFileDialogEvents, IFileDialogControlEvents)]
struct DialogEvents {
    configure: Rc<Cell<bool>>,
    selection: Rc<RefCell<Option<PathBuf>>>,
    direction: Direction,
}

#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for DialogEvents_Impl {
    fn OnFileOk(&self, _: Ref<'_, IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnFolderChanging(&self, _: Ref<'_, IFileDialog>, _: Ref<'_, IShellItem>) -> Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _: Ref<'_, IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<'_, IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<'_, IFileDialog>,
        _: Ref<'_, IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _: Ref<'_, IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _: Ref<'_, IFileDialog>,
        _: Ref<'_, IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}

#[allow(non_snake_case)]
impl IFileDialogControlEvents_Impl for DialogEvents_Impl {
    fn OnButtonClicked(&self, controls: Ref<'_, IFileDialogCustomize>, id: u32) -> Result<()> {
        if id != CONFIGURE {
            return Ok(());
        }
        let dialog: IFileDialog = controls.ok()?.cast()?;
        // This is the active dialog on the same COM apartment as its callback.
        unsafe {
            if self.direction == Direction::Import {
                *self.selection.borrow_mut() = dialog
                    .GetCurrentSelection()
                    .ok()
                    .and_then(|item| shell_path(&item).ok())
                    .filter(|path| {
                        path.is_file()
                            && path.extension().is_some_and(|ext| {
                                ext.eq_ignore_ascii_case("csv") || ext.eq_ignore_ascii_case("xlsx")
                            })
                    });
            }
            self.configure.set(true);
            dialog.Close(CANCELLED)
        }
    }

    fn OnItemSelected(&self, _: Ref<'_, IFileDialogCustomize>, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn OnCheckButtonToggled(
        &self,
        _: Ref<'_, IFileDialogCustomize>,
        _: u32,
        _: BOOL,
    ) -> Result<()> {
        Ok(())
    }
    fn OnControlActivating(&self, _: Ref<'_, IFileDialogCustomize>, _: u32) -> Result<()> {
        Ok(())
    }
}
