#![windows_subsystem = "windows"] // 隐藏控制台窗口（调试输出将不可见）

use std::ffi::c_void;
use std::mem;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};

use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, MB_ICONERROR, MessageBoxW, SW_SHOW, ShowWindow,
    WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
};
use windows::core::{Error, GUID, HRESULT, HSTRING, PCSTR, s, w};

// ---------- Mile.Xaml 导出函数（签名以官方 Mile.Xaml.h 为准）----------
type FnMileXamlGlobalInitialize = unsafe extern "system" fn() -> i32; // HRESULT
type FnMileXamlGlobalUninitialize = unsafe extern "system" fn();
type FnMileXamlSetXamlContentForContentWindow = unsafe extern "system" fn(HWND, *mut c_void) -> i32; // HRESULT
type FnMileXamlContentWindowDefaultMessageLoop = unsafe extern "system" fn() -> i32;

struct MileXaml {
    _module: HMODULE,
    global_initialize: FnMileXamlGlobalInitialize,
    global_uninitialize: FnMileXamlGlobalUninitialize,
    set_xaml_content_for_content_window: FnMileXamlSetXamlContentForContentWindow,
    content_window_default_message_loop: FnMileXamlContentWindowDefaultMessageLoop,
}

impl MileXaml {
    /// 动态加载 Mile.Xaml.dll，不需要导入库（.lib）
    unsafe fn load() -> windows::core::Result<Self> {
        let module = LoadLibraryW(w!("Mile.Xaml.dll"))?;
        dbg!(module);
        let get = |name: PCSTR| -> windows::core::Result<unsafe extern "system" fn() -> isize> {
            GetProcAddress(module, name).ok_or_else(Error::from_thread)
        };

        Ok(Self {
            _module: module,
            global_initialize: mem::transmute(get(s!("MileXamlGlobalInitialize"))?),
            global_uninitialize: mem::transmute(get(s!("MileXamlGlobalUninitialize"))?),
            set_xaml_content_for_content_window: mem::transmute(get(s!(
                "MileXamlSetXamlContentForContentWindow"
            ))?),
            content_window_default_message_loop: mem::transmute(get(s!(
                "MileXamlContentWindowDefaultMessageLoop"
            ))?),
        })
    }
}

// ---------- 极简 WinRT 互操作：用 XamlReader.Load 把 XAML 文本变成 FrameworkElement ----------
// windows crate 不提供 Windows.UI.Xaml 的投影，所以这里手写 IID 与虚表调用。
// IID_IXamlReaderStatics 取自 Windows SDK 的 Windows.Foundation.UniversalApiContract.winmd。
const IID_IXAMLREADER_STATICS: GUID = GUID::from_u128(0x9891c6bd_534f_4955_b85a_8a8dc0dca602);

#[link(name = "combase", kind = "raw-dylib")]
unsafe extern "system" {
    fn RoGetActivationFactory(
        activatable_class_id: *mut c_void,
        iid: *const GUID,
        factory: *mut *mut c_void,
    ) -> HRESULT;
}

type FnRelease = unsafe extern "system" fn(*mut c_void) -> u32;
// IXamlReaderStatics::Load(HSTRING, IInspectable**)，位于虚表第 6 项
// （IUnknown 3 项 + IInspectable 3 项之后）。
type FnXamlReaderLoad = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

unsafe fn com_release(instance: *mut c_void) {
    let release: FnRelease = mem::transmute(*(instance as *mut *const *mut c_void).read().add(2));
    release(instance);
}

/// HSTRING 在 ABI 里就是指针值本身（windows-core 的 HSTRING 是 repr(transparent)），
/// 传参时要按值取出，而不是传它的地址。
unsafe fn hstring_abi(value: &HSTRING) -> *mut c_void {
    mem::transmute_copy(value)
}

/// 解析 XAML 文本，返回拥有一个引用的 Windows.UI.Xaml.FrameworkElement。
unsafe fn xaml_reader_load(xaml: &str) -> windows::core::Result<*mut c_void> {
    let class_id: HSTRING = "Windows.UI.Xaml.Markup.XamlReader".into();
    let mut factory: *mut c_void = std::ptr::null_mut();
    let hr = RoGetActivationFactory(
        hstring_abi(&class_id),
        &IID_IXAMLREADER_STATICS,
        &mut factory,
    );
    hr.ok()?;

    let xaml: HSTRING = xaml.into();
    let mut element: *mut c_void = std::ptr::null_mut();
    let load: FnXamlReaderLoad =
        mem::transmute(*(factory as *mut *const *mut c_void).read().add(6));
    let hr = load(factory, hstring_abi(&xaml), &mut element);
    com_release(factory);

    hr.ok()?;
    Ok(element)
}

// ---------- 按钮点击事件 ----------
// XamlReader.Load 不支持 XAML 里写 Click="..."（没有代码绑定），所以解析完成后
// 用 FrameworkElement.FindName 找到按钮，再通过 ButtonBase.add_Click 挂接回调。
// IID 与虚表槽位同样取自 Windows.Foundation.UniversalApiContract.winmd：
//   IFrameworkElement.FindName -> 槽位 51
//   IButtonBase.add_Click      -> 槽位 14
//   ITextBlock.put_Text        -> 槽位 27
const IID_IFRAMEWORKELEMENT: GUID = GUID::from_u128(0xa391d09b_4a99_4b7c_9d8d_6fa5d01f6fbf);
const IID_IBUTTONBASE: GUID = GUID::from_u128(0xfa002c1a_494e_46cf_91d4_e14a8d798674);
const IID_ITEXTBLOCK: GUID = GUID::from_u128(0xae2d9271_3b4a_45fc_8468_f7949548f4d5);

type FnQueryInterface = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type FnFindName = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;
type FnAddClick = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;
type FnPutText = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;

const E_POINTER: HRESULT = HRESULT(0x80004003u32 as i32);
const E_NOINTERFACE: HRESULT = HRESULT(0x80004002u32 as i32);

unsafe fn com_query_interface(instance: *mut c_void, iid: &GUID) -> *mut c_void {
    let query: FnQueryInterface = mem::transmute(*(instance as *mut *const *mut c_void).read());
    let mut out: *mut c_void = std::ptr::null_mut();
    if query(instance, iid, &mut out).is_ok() {
        out
    } else {
        std::ptr::null_mut()
    }
}

unsafe fn find_name(root: *mut c_void, name: &str) -> windows::core::Result<*mut c_void> {
    let element = com_query_interface(root, &IID_IFRAMEWORKELEMENT);
    if element.is_null() {
        return Err(Error::from_hresult(E_NOINTERFACE));
    }

    let name: HSTRING = name.into();
    let find: FnFindName =
        mem::transmute(*(element as *mut *const *mut c_void).read().add(51));
    let mut child: *mut c_void = std::ptr::null_mut();
    let hr = find(element, hstring_abi(&name), &mut child);
    com_release(element);

    hr.ok()?;
    Ok(child)
}

// 最小实现的 Windows.UI.Xaml.RoutedEventHandler COM 对象（IUnknown + IInspectable
// 的 6 个方法与 Invoke），作为按钮点击回调。
#[repr(C)]
struct ClickHandler {
    vtbl: *const ClickHandlerVtbl,
    ref_count: AtomicU32,
}

#[repr(C)]
struct ClickHandlerVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    invoke: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT,
}

unsafe impl Sync for ClickHandler {}

static CLICK_HANDLER_VTBL: ClickHandlerVtbl = ClickHandlerVtbl {
    query_interface: click_handler_query_interface,
    add_ref: click_handler_add_ref,
    release: click_handler_release,
    invoke: click_handler_invoke,
};

static CLICK_HANDLER: ClickHandler = ClickHandler {
    vtbl: &CLICK_HANDLER_VTBL,
    ref_count: AtomicU32::new(1),
};

static CLICK_COUNT: AtomicU32 = AtomicU32::new(0);
static TEXT_BLOCK: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

unsafe extern "system" fn click_handler_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
    const IID_IAGILEOBJECT: GUID = GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);

    if out.is_null() {
        return E_POINTER;
    }
    if *iid == IID_IUNKNOWN || *iid == IID_IAGILEOBJECT {
        click_handler_add_ref(this);
        *out = this;
        HRESULT(0)
    } else {
        *out = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn click_handler_add_ref(this: *mut c_void) -> u32 {
    (*(this as *const ClickHandler)).ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn click_handler_release(this: *mut c_void) -> u32 {
    // 回调对象是静态的，计数归零也不释放内存（进程退出时一并回收）。
    (*(this as *const ClickHandler)).ref_count.fetch_sub(1, Ordering::Relaxed) - 1
}

unsafe extern "system" fn click_handler_invoke(
    _this: *mut c_void,
    _sender: *mut c_void,
    _args: *mut c_void,
) -> HRESULT {
    let count = CLICK_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    let text: HSTRING = format!("按钮被点击了 {count} 次！").into();

    let block = TEXT_BLOCK.load(Ordering::Relaxed);
    if !block.is_null() {
        let put_text: FnPutText =
            mem::transmute(*(block as *mut *const *mut c_void).read().add(27));
        put_text(block, hstring_abi(&text));
    }
    HRESULT(0)
}

unsafe fn attach_click_handler(button: *mut c_void) -> windows::core::Result<()> {
    let button_base = com_query_interface(button, &IID_IBUTTONBASE);
    if button_base.is_null() {
        return Err(Error::from_hresult(E_NOINTERFACE));
    }

    let add: FnAddClick =
        mem::transmute(*(button_base as *mut *const *mut c_void).read().add(14));
    let mut token: i64 = 0;
    let hr = add(
        button_base,
        &CLICK_HANDLER as *const ClickHandler as *mut c_void,
        &mut token,
    );
    com_release(button_base);

    hr.ok()
}

fn main() -> windows::core::Result<()> {
    unsafe {
        dbg!("1. 加载 Mile.Xaml.dll（确保它与 exe 在同一目录）");
        // 1. 加载 Mile.Xaml.dll（确保它与 exe 在同一目录）
        let mile = MileXaml::load()?;

        dbg!("2. 初始化 XAML 运行环境");
        // 2. 初始化 XAML 运行环境
        // XAML Islands 要求当前线程是 STA 单元，必须先初始化 COM（对应
        // C++ 示例里的 winrt::init_apartment / CoInitializeEx(coinit_apartment_threaded)）。
        let hr = RoInitialize(RO_INIT_SINGLETHREADED);
        if let Err(e) = hr {
            if e.code() != RPC_E_CHANGED_MODE {
                return Err(e);
            }
        }
        windows::core::HRESULT((mile.global_initialize)()).ok()?;

        dbg!("3. 读取并解析 XAML");
        // 3. 读取并解析 XAML
        //    MileXamlSetXamlContentForContentWindow 需要的是 FrameworkElement，
        //    不是 XBF 字节流，所以这里用 XamlReader 把 XAML 文本解析成元素。
        let xaml = match std::fs::read_to_string("IslandContent.xaml") {
            Ok(text) => text,
            Err(_) => {
                MessageBoxW(
                    None,
                    w!("未找到 IslandContent.xaml，请把它放到 exe 同目录。"),
                    w!("Mile.Xaml Rust Demo"),
                    MB_ICONERROR,
                );
                return Err(Error::from_thread());
            }
        };

        // 4. 创建宿主窗口
        //    必须使用 MileXamlGlobalInitialize 注册的 Mile.Xaml.ContentWindow 类：
        //    它的 WM_CREATE 才会创建并挂接 DesktopWindowXamlSource。
        let hinstance = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("Mile.Xaml.ContentWindow"),
            w!("Mile.Xaml Rust Demo"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            None,
            None,
            Some(HINSTANCE(hinstance.0)),
            None,
        )?;

        // 5. 注入 XAML 内容：NanaZip 就是这样的调用顺序
        //    （设置内容 → 显示 → 默认内容窗口消息循环）
        let content = xaml_reader_load(&xaml)?;
        let set_result = windows::core::HRESULT((mile.set_xaml_content_for_content_window)(
            hwnd, content,
        ));
        if set_result.is_ok() {
            // 给 XAML 里的按钮挂上点击事件，并缓存 TextBlock 用于显示点击次数。
            let button = find_name(content, "ClickButton")?;
            attach_click_handler(button)?;
            com_release(button);

            let text_block = find_name(content, "HelloText")?;
            // QI 得到的引用一直保留在 TEXT_BLOCK 里，随内容树存活。
            TEXT_BLOCK.store(
                com_query_interface(text_block, &IID_ITEXTBLOCK),
                Ordering::Relaxed,
            );
            com_release(text_block);
        }
        // Mile.Xaml 内部会 AddRef 一份内容，这里释放我们自己的引用。
        com_release(content);
        set_result.ok()?;

        // 6. 显示并进入 Mile.Xaml 提供的消息循环
        ShowWindow(hwnd, SW_SHOW);
        (mile.content_window_default_message_loop)();

        // 7. 清理
        (mile.global_uninitialize)();
        RoUninitialize();
        Ok(())
    }
}
