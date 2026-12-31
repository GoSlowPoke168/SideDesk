//! Microsoft's Remote Desktop control (mstscax.dll), the only thing Windows offers to show a child session with.
//! atl.dll, a part of Windows, is the container that every ActiveX control needs around it.

use crate::{Size, Window, crypto};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{E_NOTIMPL, HWND, LPARAM, RECT, RPC_E_CHANGED_MODE, VARIANT_BOOL};
use windows::Win32::System::Com::{
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO, IConnectionPoint, IConnectionPointContainer,
    IDispatch, IDispatch_Impl, ITypeInfo,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::Win32::System::Ole::{DISPID_PROPERTYPUT, OleInitialize};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, EnumChildWindows, GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WINDOW_EX_STYLE, WS_CHILD, WS_VISIBLE,
};
use windows::core::{BOOL, BSTR, Error, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Result, implement, interface, s, w};

windows::core::link!("atl.dll" "system" fn AtlAxWinInit() -> BOOL);
windows::core::link!("atl.dll" "system" fn AtlAxGetControl(window: HWND, control: *mut *mut c_void) -> HRESULT);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Connected,
    LoginComplete,
    Disconnected(i32),
    FatalError(i32),
    LogonError(i32),
}

const SWITCHES: [(&str, bool); 16] = [
    ("EnableCredSspSupport", true),
    ("RedirectClipboard", false),
    ("RedirectDrives", false),
    ("RedirectPrinters", false),
    ("RedirectPorts", false),
    ("RedirectSmartCards", false),
    ("RedirectDevices", false),
    ("RedirectPOSDevices", false),
    ("AudioCaptureRedirectionMode", false),
    ("RedirectDirectX", false),
    ("GrabFocusOnConnect", false),
    ("DisplayConnectionBar", false),
    ("PinConnectionBar", false),
    ("SmartSizing", false),
    // The host connects again itself, because it knows whether the session still exists.
    ("EnableAutoReconnect", false),
    ("BandwidthDetection", false),
];

const NUMBERS: [(&str, i32); 4] = [
    // No question about the certificate of this very computer.
    ("AuthenticationLevel", 0),
    // The small cache for pictures, which saves 80 MB.
    ("ClientProtocolSpec", 2),
    ("allowBackgroundInput", 0),
    // A local network.
    ("NetworkConnectionType", 6),
];

pub struct RdpControl {
    container: HWND,
    control: IDispatch,
    events: IConnectionPoint,
    cookie: u32,
}

impl RdpControl {
    /// Fills `parent`. `tell` is called from inside the control, so it should only take note of the event.
    /// The thread needs a message loop.
    pub fn new(parent: Window, size: Size, tell: impl Fn(Event) + Send + Sync + 'static) -> Result<Self> {
        // SAFETY: plain calls with valid arguments. AtlAxGetControl hands over a reference, which `control` then owns.
        unsafe {
            if let Err(error) = OleInitialize(None)
                && error.code() == RPC_E_CHANGED_MODE
            {
                return Err(error);
            }
            AtlAxWinInit().ok()?;
            // MsRdpClient9NotSafeForScripting
            let container = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("AtlAxWin"),
                w!("{8b918b82-7985-4c24-89df-c33ad2bbfbcd}"),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                size.width,
                size.height,
                Some(HWND(parent.0 as _)),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let mut raw = std::ptr::null_mut();
            AtlAxGetControl(container, &mut raw).ok()?;
            let control: IDispatch = IUnknown::from_raw(raw).cast()?;

            let sink: IMsTscAxEvents = Sink { tell: Box::new(tell) }.into();
            let events = control.cast::<IConnectionPointContainer>()?.FindConnectionPoint(&IMsTscAxEvents::IID)?;
            let cookie = events.Advise(&sink)?;
            Ok(Self { container, control, events, cookie })
        }
    }

    /// Shows the child session of this session, and shares nothing of this one with it. Comes before everything else.
    pub fn configure(&self, size: Size, scale_percent: u32) -> Result<()> {
        put(&self.control, "Server", "localhost")?;
        put(&self.control, "DesktopWidth", size.width)?;
        put(&self.control, "DesktopHeight", size.height)?;
        put(&self.control, "ColorDepth", 32)?;
        let advanced = self.advanced()?;
        for (name, on) in SWITCHES {
            put(&advanced, name, on)?;
        }
        for (name, number) in NUMBERS {
            put(&advanced, name, number)?;
        }
        let secured = IDispatch::try_from(&get(&self.control, "SecuredSettings3")?)?;
        // Windows' own keys stay here, and sound isn't played.
        put(&secured, "KeyboardHookMode", 0)?;
        put(&secured, "AudioRedirectionMode", 2)?;
        self.extended("ConnectToChildSession", VARIANT::from(true))?;
        self.extended("DesktopScaleFactor", VARIANT::from(scale_percent))?;
        self.extended("DeviceScaleFactor", VARIANT::from(100u32))?;
        // Newer Windows: the older security dialog, which this connection never needs.
        _ = self.extended("RedirectionWarningDialogVersion", VARIANT::from(1u32));
        self.no_second_prompt()
    }

    fn extended(&self, name: &str, value: VARIANT) -> Result<()> {
        // The name has to be a BSTR.
        let text = BSTR::from(name);
        let settings: IMsRdpExtendedSettings = self.control.cast()?;
        // SAFETY: the name and the value live through the call, which copies them.
        named(name, unsafe { settings.put_property(PCWSTR(text.as_ptr()), &value) }.ok())
    }

    /// The password is copied for the control and that copy wiped; the caller wipes its own.
    pub fn set_account(&self, domain: &str, user: &str, password: &[u16]) -> Result<()> {
        put(&self.control, "Domain", domain)?;
        put(&self.control, "UserName", user)?;
        let advanced = self.advanced()?;
        let mut secret = VARIANT::from(BSTR::from_wide(password));
        let result = invoke(&advanced, "ClearTextPassword", DISPATCH_PROPERTYPUT, std::slice::from_mut(&mut secret));
        // SAFETY: the variant was made from a BSTR and still owns it; the length is that of its own buffer.
        unsafe {
            let inner = &secret.Anonymous.Anonymous;
            if inner.vt == VT_BSTR && !inner.Anonymous.bstrVal.is_empty() {
                let text = &inner.Anonymous.bstrVal;
                crypto::wipe_text(std::slice::from_raw_parts_mut(text.as_ptr().cast_mut(), text.len()));
            }
        }
        result.map(drop)
    }

    /// With the account it still has.
    pub fn connect_again(&self, size: Size) -> Result<()> {
        put(&self.control, "DesktopWidth", size.width)?;
        put(&self.control, "DesktopHeight", size.height)?;
        self.connect()
    }

    pub fn connect(&self) -> Result<()> {
        invoke(&self.control, "Connect", DISPATCH_METHOD, &mut []).map(drop)
    }

    pub fn disconnect(&self) -> Result<()> {
        invoke(&self.control, "Disconnect", DISPATCH_METHOD, &mut []).map(drop)
    }

    /// Changes the size of the session's desktop.
    pub fn resize_session(&self, size: Size, scale_percent: u32) -> Result<()> {
        let millimetres = |pixels: i32| (f64::from(pixels) * 25.4 / 96.0 * 100.0 / f64::from(scale_percent)) as u32;
        let (width, height) = (size.width as u32, size.height as u32);
        // Arguments go in back to front.
        let mut arguments = [100, scale_percent, 0, millimetres(size.height), millimetres(size.width), height, width].map(VARIANT::from);
        invoke(&self.control, "UpdateSessionDisplaySettings", DISPATCH_METHOD, &mut arguments).map(drop)
    }

    /// Makes the control as large as its parent has become.
    pub fn fill(&self, size: Size) {
        // SAFETY: a plain call; the window belongs to this value.
        unsafe { _ = SetWindowPos(self.container, None, 0, 0, size.width, size.height, SWP_NOACTIVATE | SWP_NOZORDER) };
    }

    /// The control keeps drawing at its old size after some changes until it is resized once more. True when it was right.
    pub fn check_size(&self, size: Size) -> bool {
        let Some(drawn) = self.drawn_size() else { return true };
        if drawn != size {
            self.fill(Size { width: size.width, height: size.height - 1 });
            self.fill(size);
        }
        drawn == size
    }

    /// The size of the window it draws in, once there is one.
    fn drawn_size(&self) -> Option<Size> {
        unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
            if crate::window::class(Window(window.0 as isize)) != "UIMainClass" {
                return true.into();
            }
            // SAFETY: the place below, which only this call uses meanwhile.
            unsafe { *(found.0 as *mut HWND) = window };
            false.into()
        }
        let (mut found, mut area) = (HWND::default(), RECT::default());
        // SAFETY: both places outlive the calls.
        unsafe {
            _ = EnumChildWindows(Some(self.container), Some(look), LPARAM(&raw mut found as isize));
            (!found.is_invalid() && GetWindowRect(found, &mut area).is_ok())
                .then(|| Size { width: area.right - area.left, height: area.bottom - area.top })
        }
    }

    /// More about why a connection ended.
    pub fn extended_reason(&self) -> Result<i32> {
        i32::try_from(&get(&self.control, "ExtendedDisconnectReason")?)
    }

    /// Windows' words for the end of a connection.
    pub fn describe(&self, reason: i32, extended: i32) -> Result<String> {
        let mut arguments = [extended as u32, reason as u32].map(VARIANT::from);
        let text = invoke(&self.control, "GetErrorDescription", DISPATCH_METHOD, &mut arguments)?;
        Ok(BSTR::try_from(&text)?.display().to_string())
    }

    fn advanced(&self) -> Result<IDispatch> {
        IDispatch::try_from(&get(&self.control, "AdvancedSettings9")?)
    }

    /// After a wrong password Windows would ask again in a box of its own, in a corner of the screen, and SideDesk
    /// would not hear of it.
    fn no_second_prompt(&self) -> Result<()> {
        const SETTINGS: GUID = GUID::from_u128(0x4f6996d5_d7b1_412c_b0ff_063718566907); // IMsRdpClientNonScriptable5
        const PUT_ALLOW_PROMPTING_FOR_CREDENTIALS: usize = 63;
        // SAFETY: the interface is asked for by its id, so its table has this function (mstscax.idl) at that place.
        unsafe {
            let mut raw = std::ptr::null_mut();
            self.control.query(&SETTINGS, &mut raw).ok()?;
            let settings = IUnknown::from_raw(raw);
            let table = *raw.cast::<*const *const c_void>();
            let put: unsafe extern "system" fn(*mut c_void, VARIANT_BOOL) -> HRESULT =
                std::mem::transmute(*table.add(PUT_ALLOW_PROMPTING_FOR_CREDENTIALS));
            put(settings.as_raw(), VARIANT_BOOL(0)).ok()
        }
    }
}

impl Drop for RdpControl {
    fn drop(&mut self) {
        // SAFETY: undoes the Advise of `new`.
        unsafe { _ = self.events.Unadvise(self.cookie) };
    }
}

fn put(object: &IDispatch, name: &str, value: impl Into<VARIANT>) -> Result<()> {
    named(name, invoke(object, name, DISPATCH_PROPERTYPUT, &mut [value.into()]).map(drop))
}

/// An error that says which setting it was.
fn named<T>(name: &str, result: Result<T>) -> Result<T> {
    result.map_err(|error| Error::new(error.code(), format!("{name}: {}", error.message())))
}

fn get(object: &IDispatch, name: &str) -> Result<VARIANT> {
    invoke(object, name, DISPATCH_PROPERTYGET, &mut [])
}

/// Calls by name, with the arguments back to front.
fn invoke(object: &IDispatch, name: &str, how: DISPATCH_FLAGS, arguments: &mut [VARIANT]) -> Result<VARIANT> {
    let name = HSTRING::from(name);
    let (mut id, mut put) = (0, DISPID_PROPERTYPUT);
    let mut parameters = DISPPARAMS { rgvarg: arguments.as_mut_ptr(), cArgs: arguments.len() as u32, ..Default::default() };
    if how == DISPATCH_PROPERTYPUT {
        (parameters.rgdispidNamedArgs, parameters.cNamedArgs) = (&mut put, 1);
    }
    let (mut result, mut exception) = (VARIANT::default(), EXCEPINFO::default());
    // SAFETY: every pointer is to a local that outlives the call, and the counts match the arrays.
    unsafe {
        object.GetIDsOfNames(&GUID::zeroed(), &PCWSTR(name.as_ptr()), 1, 0, &mut id)?;
        let done = object.Invoke(id, &GUID::zeroed(), 0, how, &parameters, Some(&mut result), Some(&mut exception), None);
        let said = ManuallyDrop::take(&mut exception.bstrDescription);
        drop((ManuallyDrop::take(&mut exception.bstrSource), ManuallyDrop::take(&mut exception.bstrHelpFile)));
        done.map_err(|e| if said.is_empty() { e } else { Error::new(e.code(), said.display().to_string()) })?;
    }
    Ok(result)
}

#[interface("302D8188-0052-4807-806A-362B628F9AC5")]
unsafe trait IMsRdpExtendedSettings: IUnknown {
    fn put_property(&self, name: PCWSTR, value: *const VARIANT) -> HRESULT;
    fn get_property(&self, name: PCWSTR, value: *mut VARIANT) -> HRESULT;
}

#[interface("336D5562-EFA8-482E-8CB3-C5C0FC7A7DB6")]
unsafe trait IMsTscAxEvents: IDispatch {}

#[implement(IMsTscAxEvents)]
struct Sink {
    tell: Box<dyn Fn(Event) + Send + Sync>,
}

impl IMsTscAxEvents_Impl for Sink_Impl {}

impl IDispatch_Impl for Sink_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }

    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }

    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        parameters: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        // SAFETY: the control passes valid parameters, or none.
        let code = unsafe { parameters.as_ref().filter(|p| p.cArgs > 0).and_then(|p| i32::try_from(&*p.rgvarg).ok()).unwrap_or(0) };
        (self.tell)(match id {
            2 => Event::Connected,
            3 => Event::LoginComplete,
            4 => Event::Disconnected(code),
            10 => Event::FatalError(code),
            22 => Event::LogonError(code),
            _ => return Ok(()),
        });
        Ok(())
    }
}

/// Remote Desktop moves the user's own pointer whenever the pointer of its session is moved. This points the control's
/// import of SetCursorPos, in this process only, at a function that does nothing.
pub fn leave_pointer_alone() -> bool {
    extern "system" fn ignore(_: i32, _: i32) -> BOOL {
        true.into()
    }
    // SAFETY: walks the import table of a loaded 64-bit module, whose layout is fixed, and changes the one entry that
    // holds the address of SetCursorPos while that page is writable.
    unsafe {
        let Ok(module) = GetModuleHandleW(w!("mstscax.dll")) else { return false };
        let Some(real) = GetModuleHandleW(w!("user32.dll")).ok().and_then(|user| GetProcAddress(user, s!("SetCursorPos"))) else { return false };
        let base = module.0.cast::<u8>();
        let number = |at: *const u8| at.cast::<i32>().read_unaligned() as usize;
        const IMPORT_TABLE: usize = 24 + 112 + 8;
        const DESCRIPTOR_SIZE: usize = 20;
        const FIRST_THUNK: usize = 16;
        let mut entry = base.add(number(base.add(number(base.add(0x3C)) + IMPORT_TABLE)));
        while number(entry.add(FIRST_THUNK)) != 0 {
            let mut slot = base.add(number(entry.add(FIRST_THUNK))).cast::<usize>();
            while *slot != 0 {
                if *slot == real as usize {
                    let mut before = PAGE_PROTECTION_FLAGS(0);
                    if VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut before).is_err() {
                        return false;
                    }
                    *slot = ignore as *const () as usize;
                    return VirtualProtect(slot.cast(), size_of::<usize>(), before, &mut before).is_ok();
                }
                slot = slot.add(1);
            }
            entry = entry.add(DESCRIPTOR_SIZE);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_window::HostWindow;

    /// In a window that is never shown, and without connecting: only that the control knows every name and takes every value.
    #[test]
    fn the_control_takes_all_settings() {
        crate::leave_session_alone();
        let size = Size { width: 1680, height: 1188 };
        let window = HostWindow::new(size).unwrap();
        let control = RdpControl::new(window.window(), size, |_| {}).unwrap();
        control.configure(size, 150).unwrap();
        let advanced = control.advanced().unwrap();
        // Some can only be written.
        let kept = |name| get(&advanced, name).ok();
        let switches: Vec<_> = SWITCHES.iter().filter_map(|(name, on)| Some((name, bool::try_from(&kept(name)?).ok() == Some(*on)))).collect();
        let numbers: Vec<_> = NUMBERS.iter().filter_map(|(name, n)| Some((name, i32::try_from(&kept(name)?).ok() == Some(*n)))).collect();
        assert!(switches.len() > 10 && switches.iter().chain(&numbers).all(|(_, same)| *same));
        assert_eq!(i32::try_from(&get(&control.control, "DesktopWidth").unwrap()).ok(), Some(1680));
        assert!(put(&advanced, "NoSuchSetting", 1).is_err());
        assert!(control.check_size(size));
    }
}
