#![cfg(windows)]

use std::{
    cell::Cell,
    ffi::{OsStr, OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    process::Command,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};
use windows::{
    Win32::{
        Foundation::{
            CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOTIMPL,
            E_OUTOFMEMORY, E_POINTER, HMODULE, S_FALSE, S_OK,
        },
        System::{
            Com::{CoTaskMemAlloc, CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl},
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
                GetModuleHandleExW,
            },
        },
        UI::Shell::{
            ECF_DEFAULT, ECF_HASSUBCOMMANDS, ECS_ENABLED, ECS_HIDDEN, IEnumExplorerCommand,
            IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray,
            SIGDN_FILESYSPATH,
        },
    },
    core::{
        BOOL, Error, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement,
    },
};

const CLSID: GUID = GUID::from_u128(0xcae1c974_42d6_4370_bc02_86a0bd0ec9bd);
static OBJECTS: AtomicU32 = AtomicU32::new(0);
static SERVER_LOCKS: AtomicU32 = AtomicU32::new(0);

struct Lifetime;
impl Lifetime {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Menu,
    Open,
    Restore,
    Refresh,
}
const ACTIONS: [Action; 3] = [Action::Open, Action::Restore, Action::Refresh];

impl Action {
    fn title(self) -> &'static str {
        match self {
            Self::Menu => "Thay đổi Icon Thư mục",
            Self::Open => "Mở trình đổi icon",
            Self::Restore => "Khôi phục icon gốc",
            Self::Refresh => "Làm mới icon",
        }
    }

    fn resource(self) -> &'static str {
        match self {
            Self::Menu | Self::Open => ",-101",
            Self::Restore => ",-102",
            Self::Refresh => ",-103",
        }
    }

    fn argument(self) -> Option<&'static str> {
        match self {
            Self::Menu | Self::Open => None,
            Self::Restore => Some("--restore"),
            Self::Refresh => Some("--refresh"),
        }
    }

    fn id(self) -> GUID {
        match self {
            Self::Menu => CLSID,
            Self::Open => GUID::from_u128(0xcae1c974_42d6_4370_bc02_86a0bd0ec9be),
            Self::Restore => GUID::from_u128(0xcae1c974_42d6_4370_bc02_86a0bd0ec9bf),
            Self::Refresh => GUID::from_u128(0xcae1c974_42d6_4370_bc02_86a0bd0ec9c0),
        }
    }
}

fn shell_string(text: &OsStr) -> Result<PWSTR> {
    let utf16: Vec<u16> = text.encode_wide().chain(Some(0)).collect();
    let buffer = unsafe { CoTaskMemAlloc(utf16.len() * 2) }.cast::<u16>();
    if buffer.is_null() {
        return Err(Error::from_hresult(E_OUTOFMEMORY));
    }
    unsafe {
        ptr::copy_nonoverlapping(utf16.as_ptr(), buffer, utf16.len());
    }
    Ok(PWSTR(buffer))
}

fn executable() -> Result<PathBuf> {
    let mut module = HMODULE::default();
    // FROM_ADDRESS interprets the pointer as an address in this DLL, not as text.
    let address = PCWSTR(DllGetClassObject as *const () as *const u16);
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address,
            &mut module,
        )?;
    }
    let mut path = vec![0; 32768];
    let count = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    if count == 0 || count >= path.len() {
        return Err(Error::from_thread());
    }
    let mut executable = PathBuf::from(OsString::from_wide(&path[..count]));
    executable.set_file_name("ExtraIconFolder.exe");
    Ok(executable)
}

#[implement(IExplorerCommand)]
struct ShellCommand {
    action: Action,
    app: PathBuf,
    _lifetime: Lifetime,
}
impl ShellCommand {
    fn create(action: Action, app: PathBuf) -> IExplorerCommand {
        Self {
            action,
            app,
            _lifetime: Lifetime::new(),
        }
        .into()
    }
}

impl IExplorerCommand_Impl for ShellCommand_Impl {
    fn GetTitle(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        shell_string(OsStr::new(self.action.title()))
    }

    fn GetIcon(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        let mut icon = OsString::from("\"");
        icon.push(&self.app);
        icon.push("\"");
        icon.push(self.action.resource());
        shell_string(&icon)
    }

    fn GetToolTip(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        shell_string(OsStr::new(self.action.title()))
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(self.action.id())
    }

    fn GetState(&self, selection: Ref<IShellItemArray>, _: BOOL) -> Result<u32> {
        let one = selection
            .as_ref()
            .and_then(|items| unsafe { items.GetCount().ok() })
            == Some(1);
        Ok(if one || selection.as_ref().is_none() {
            ECS_ENABLED.0
        } else {
            ECS_HIDDEN.0
        } as u32)
    }

    fn Invoke(&self, selection: Ref<IShellItemArray>, _: Ref<IBindCtx>) -> Result<()> {
        let items = selection.ok()?;
        if unsafe { items.GetCount()? } != 1 {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let item = unsafe { items.GetItemAt(0)? };
        let path = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        if path.0.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let target = unsafe { OsString::from_wide(path.as_wide()) };
        unsafe {
            CoTaskMemFree(Some(path.0.cast()));
        }

        let mut process = Command::new(&self.app);
        process.arg("--folder").arg(target);
        if let Some(action) = self.action.argument() {
            process.arg(action);
        }
        process.spawn().map_err(Error::from)?;
        Ok(())
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(if matches!(self.action, Action::Menu) {
            ECF_HASSUBCOMMANDS.0
        } else {
            ECF_DEFAULT.0
        } as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        if !matches!(self.action, Action::Menu) {
            return Err(Error::from_hresult(E_NOTIMPL));
        }
        Ok(CommandList::create(0, self.app.clone()))
    }
}

#[implement(IEnumExplorerCommand)]
struct CommandList {
    next: Cell<usize>,
    app: PathBuf,
    _lifetime: Lifetime,
}
impl CommandList {
    fn create(next: usize, app: PathBuf) -> IEnumExplorerCommand {
        Self {
            next: Cell::new(next),
            app,
            _lifetime: Lifetime::new(),
        }
        .into()
    }
}
impl IEnumExplorerCommand_Impl for CommandList_Impl {
    fn Next(
        &self,
        count: u32,
        output: *mut Option<IExplorerCommand>,
        fetched: *mut u32,
    ) -> HRESULT {
        if output.is_null() || (count != 1 && fetched.is_null()) {
            return E_POINTER;
        }
        let start = self.next.get();
        let available = ACTIONS.len().saturating_sub(start).min(count as usize);
        for (index, action) in ACTIONS
            .iter()
            .copied()
            .skip(start)
            .take(available)
            .enumerate()
        {
            unsafe {
                output
                    .add(index)
                    .write(Some(ShellCommand::create(action, self.app.clone())));
            }
        }
        if !fetched.is_null() {
            unsafe {
                fetched.write(available as u32);
            }
        }
        self.next.set(start + available);
        if available == count as usize {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, count: u32) -> Result<()> {
        let available = ACTIONS.len().saturating_sub(self.next.get());
        self.next
            .set(self.next.get() + (count as usize).min(available));
        if count as usize <= available {
            Ok(())
        } else {
            Err(Error::from_hresult(S_FALSE))
        }
    }

    fn Reset(&self) -> Result<()> {
        self.next.set(0);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        Ok(CommandList::create(self.next.get(), self.app.clone()))
    }
}

#[implement(IClassFactory)]
struct Factory {
    _lifetime: Lifetime,
}
impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        output: *mut *mut c_void,
    ) -> Result<()> {
        if output.is_null() || iid.is_null() {
            return Err(Error::from_hresult(E_POINTER));
        }
        unsafe {
            output.write(ptr::null_mut());
        }
        if outer.as_ref().is_some() {
            return Err(Error::from_hresult(CLASS_E_NOAGGREGATION));
        }
        let command = ShellCommand::create(Action::Menu, executable()?);
        unsafe { command.query(iid, output) }.ok()
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            SERVER_LOCKS.fetch_add(1, Ordering::Relaxed);
        } else {
            let _ = SERVER_LOCKS.try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_sub(1)
            });
        }
        Ok(())
    }
}

/// Explorer passes valid COM identifiers and writable interface storage.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    classid: *const GUID,
    iid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    if classid.is_null() || iid.is_null() || output.is_null() {
        return E_POINTER;
    }
    unsafe {
        output.write(ptr::null_mut());
    }
    if unsafe { *classid } != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory {
        _lifetime: Lifetime::new(),
    }
    .into();
    unsafe { factory.query(iid, output) }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Acquire) == 0 && SERVER_LOCKS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_factory_exposes_the_three_menu_actions() -> Result<()> {
        unsafe {
            let mut raw = ptr::null_mut();
            DllGetClassObject(&CLSID, &IClassFactory::IID, &mut raw).ok()?;
            let factory = IClassFactory::from_raw(raw);
            assert_eq!(DllCanUnloadNow(), S_FALSE);
            let command: IExplorerCommand = factory.CreateInstance(None::<&IUnknown>)?;
            assert_eq!(command.GetFlags()?, ECF_HASSUBCOMMANDS.0 as u32);
            let children = command.EnumSubCommands()?;
            let mut output: [Option<IExplorerCommand>; 4] = [None, None, None, None];
            let mut count = 0;
            assert_eq!(children.Next(&mut output, Some(&mut count)), S_FALSE);
            assert_eq!(count, 3);
            for (command, action) in output.into_iter().flatten().zip(ACTIONS) {
                let text = command.GetTitle(None)?;
                assert_eq!(text.to_string()?, action.title());
                CoTaskMemFree(Some(text.0.cast()));
                assert_eq!(command.GetFlags()?, ECF_DEFAULT.0 as u32);
            }
        }
        assert_eq!(DllCanUnloadNow(), S_OK);
        Ok(())
    }
}
