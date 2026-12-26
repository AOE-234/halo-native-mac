//! Every function the game can ask Windows for, by DLL and name.
use crate::{
    bcrypt, critical, dinput, fibers, heap, locks, modules, msvcp, net, rsa, sort, sound_maths,
    streams, time, user32, winmm,
};
use hn_abi::{GuestCtx, HostFunction, loud_stop};
use hn_image::Loader;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

/// Functions in `c/`, where `HN_EXPORT` gives each the name `hn_w32_` and its own.
macro_rules! borrowed {
    ($($dll:literal: $($name:ident)*;)*) => {
        #[allow(non_snake_case)]
        mod c {
            unsafe extern "C-unwind" {
                $($(#[link_name = concat!("hn_w32_", stringify!($name))] pub fn $name(ctx: *mut hn_abi::GuestCtx);)*)*
            }
        }
        static BORROWED: &[HostFunction] = &[$($(
            HostFunction { dll: $dll, name: stringify!($name), call: c::$name, finished: true },
        )*)*];
    };
}
/// Functions of parts that are not here yet. Each stops with its own name.
macro_rules! unfinished {
    ($($dll:literal: $($name:literal)*;)*) => {
        static UNFINISHED: &[HostFunction] = &[$($(HostFunction {
            dll: $dll,
            name: $name,
            call: {
                unsafe extern "C-unwind" fn stop(_: *mut GuestCtx) {
                    loud_stop(concat!("unfinished function ", $dll, "!", $name))
                }
                stop
            },
            finished: false,
        },)*)*];
    };
}

borrowed! {
    "ADVAPI32.dll":
        RegCloseKey RegEnumKeyExA RegOpenKeyExA RegQueryInfoKeyA RegQueryValueExA;
    "api-ms-win-crt-convert-l1-1-0.dll":
        _atoi64 atof atoi atol strtod strtol strtoul wcstol wcstombs wcstoul;
    "api-ms-win-crt-environment-l1-1-0.dll":
        getenv;
    "api-ms-win-crt-filesystem-l1-1-0.dll":
        _stat64i32;
    "api-ms-win-crt-heap-l1-1-0.dll":
        _callnewh;
    "api-ms-win-crt-runtime-l1-1-0.dll":
        _beginthreadex _cexit _clearfp _configure_narrow_argv _control87 _controlfp_s _crt_at_quick_exit _crt_atexit
        _endthreadex _errno _execute_onexit_table _exit _fpreset _initialize_narrow_environment
        _initialize_onexit_table _initterm _initterm_e _invalid_parameter_noinfo _invalid_parameter_noinfo_noreturn
        _register_onexit_function _seh_filter_dll _wassert abort exit raise strerror strerror_s terminate;
    "api-ms-win-crt-stdio-l1-1-0.dll":
        __acrt_iob_func __stdio_common_vfprintf __stdio_common_vsnwprintf_s __stdio_common_vsprintf
        __stdio_common_vsprintf_s __stdio_common_vsscanf __stdio_common_vswprintf __stdio_common_vswprintf_s
        __stdio_common_vswscanf fclose fflush fgets fopen fopen_s fread fseek ftell fwrite;
    "api-ms-win-crt-string-l1-1-0.dll":
        _strdup _stricmp _strnicmp _wcsicmp _wcsnicmp isalnum isdigit isspace isupper iswalnum iswalpha iswdigit
        iswspace strcmp strcpy_s strcspn strncat strncmp strncpy strncpy_s strpbrk strspn strtok tolower toupper
        towlower wcscmp wcscpy_s wcsncmp wcsncpy_s;
    "api-ms-win-crt-time-l1-1-0.dll":
        _ctime64 _gmtime64 _gmtime64_s _localtime64_s _mkgmtime64 _time64;
    "api-ms-win-crt-utility-l1-1-0.dll":
        div ldiv rand srand;
    "GDI32.dll":
        BitBlt CreateCompatibleBitmap CreateCompatibleDC CreateDIBSection CreateFontIndirectA DeleteDC DeleteObject
        GetDIBits GetDeviceCaps GetObjectA GetTextExtentPoint32A GetTextExtentPoint32W SelectObject SetBkMode
        SetTextColor;
    "KERNEL32.dll":
        CloseHandle CreateDirectoryA CreateEventA CreateEventW CreateFileA CreateFileW
        CreateIoCompletionPort CreateMutexA CreateSemaphoreA CreateSemaphoreW CreateThread DecodePointer
        DeleteFileA EncodePointer ExitProcess ExitThread FindClose FindFirstFileA
        FindFirstFileW FindNextFileA FindNextFileW FlsAlloc FlsFree FlsGetValue FlsSetValue FlushFileBuffers
        FormatMessageA FreeEnvironmentStringsA FreeEnvironmentStringsW GetACP GetCPInfo GetCommandLineA
        GetCurrentDirectoryA GetCurrentProcess GetCurrentProcessId GetCurrentThread GetCurrentThreadId
        GetEnvironmentStrings GetEnvironmentStringsW GetEnvironmentVariableA GetFileAttributesA GetFileAttributesExA
        GetFileInformationByHandle GetFileSizeEx GetFileType GetLastError GetLocaleInfoA GetLocaleInfoEx
        GetOEMCP GetQueuedCompletionStatus GetStartupInfoA GetStartupInfoW GetStdHandle GetStringTypeA GetStringTypeW
        GetSystemDirectoryA GetSystemInfo GetThreadPriority GetThreadUILanguage
        GetWindowsDirectoryA
        InitializeSListHead InterlockedFlushSList InterlockedPopEntrySList InterlockedPushEntrySList IsDebuggerPresent
        IsProcessorFeaturePresent IsValidCodePage LCMapStringA LCMapStringEx LCMapStringW
        MoveFileA MoveFileExA MultiByteToWideChar OutputDebugStringA
        ReadFile ReadFileEx ReleaseMutex ReleaseSemaphore RemoveDirectoryA ResetEvent ResumeThread SetEndOfFile
        SetErrorMode SetEvent SetFileAttributesA SetFilePointer SetFilePointerEx SetHandleCount SetLastError
        SetPriorityClass SetThreadPriority SetUnhandledExceptionFilter Sleep SleepEx SwitchToThread
        TerminateProcess TlsAlloc TlsFree TlsGetValue TlsSetValue
        UnhandledExceptionFilter WaitForMultipleObjects WaitForMultipleObjectsEx WaitForSingleObject
        WaitForSingleObjectEx WideCharToMultiByte WriteFile;
    "ole32.dll":
        CLSIDFromString CoCreateGuid CoCreateInstance CoInitializeEx CoTaskMemAlloc CoTaskMemFree CoUninitialize
        PropVariantClear;
    "USER32.dll":
        DrawTextA DrawTextW GetWindowDC ReleaseDC wsprintfW;
    "VCRUNTIME140.dll":
        __std_exception_copy __std_exception_destroy __std_terminate __std_type_info_destroy_list _purecall
        _set_purecall_handler memchr memcmp memcpy memmove memset strchr strrchr strstr wcschr wcsstr;
}

// Owners: VCRUNTIME140, MSVCP140 and the kernel32 ones are hn-eh (P1.2); D3D and DXGI hn-d3d11 (P2.1). The app hands both in
// with `provide`. MSACM32 has no owner yet. OPENGL32 and GDI32 are only imported by the sound companions, for windows they never open
// here.
unfinished! {
    "d3d11.dll":
        "D3D11CreateDevice";
    "D3DCOMPILER_47.dll":
        "D3DCompile" "D3DGetInputSignatureBlob" "D3DReflect";
    "dxgi.dll":
        "CreateDXGIFactory1";
    "GDI32.dll":
        "GetOutlineTextMetricsA" "SetPixelFormat" "SwapBuffers";
    "KERNEL32.dll":
        "AddVectoredExceptionHandler" "RemoveVectoredExceptionHandler" "RtlCaptureContext" "RtlLookupFunctionEntry"
        "RtlUnwindEx" "RtlVirtualUnwind";
    "MSACM32.dll":
        "acmFormatSuggest" "acmStreamConvert" "acmStreamOpen" "acmStreamPrepareHeader" "acmStreamSize"
        "acmStreamUnprepareHeader";
    "MSVCP140.dll":
        "?_Xbad_alloc@std@@YAXXZ"
        "?_Xbad_function_call@std@@YAXXZ" "?_Xout_of_range@std@@YAXPEBD@Z" "?uncaught_exception@std@@YA_NXZ" "_Thrd_sleep" "_Xtime_get_ticks";
    "OPENGL32.dll":
        "glBegin" "glBindTexture" "glBlendFunc" "glClear" "glClearColor" "glClearStencil" "glColor3f" "glColor3ub"
        "glColor4f" "glColor4ub" "glCopyTexImage2D" "glCopyTexSubImage2D" "glDeleteTextures" "glDisable"
        "glDrawArrays" "glEnable" "glEnableClientState" "glEnd" "glFlush" "glGenTextures" "glGetFloatv" "glIsTexture"
        "glLineStipple" "glLineWidth" "glLoadIdentity" "glLogicOp" "glMatrixMode" "glOrtho" "glPointSize"
        "glPolygonMode" "glPopAttrib" "glPopMatrix" "glPushAttrib" "glPushMatrix" "glScaled" "glScissor"
        "glStencilFunc" "glStencilOp" "glTexCoord2d" "glTexCoord2f" "glTexEnvf" "glTexImage2D" "glTexParameteri"
        "glTranslated" "glTranslatef" "glVertex2d" "glVertex2f" "glVertex2s" "glVertex3d" "glVertexPointer"
        "glViewport" "wglCreateContext" "wglDeleteContext" "wglGetCurrentContext" "wglGetProcAddress" "wglMakeCurrent";
    "VCRUNTIME140.dll":
        "_CxxThrowException" "__C_specific_handler" "__CxxFrameHandler3" "__RTDynamicCast" "__intrinsic_setjmp"
        "longjmp";
}

/// `RaiseException`, which debuggers also use to learn a thread's name. Only that one use is finished.
unsafe extern "C-unwind" fn raise_exception(ctx: *mut GuestCtx) {
    const THREAD_NAME: u32 = 0x406D_1388;
    // SAFETY: a host function's own registers.
    let code = unsafe { (*ctx).rcx } as u32;
    if code != THREAD_NAME {
        loud_stop(&format!(
            "unfinished function KERNEL32.dll!RaiseException: exception {code:#x}"
        ));
    }
    // SAFETY: as above.
    unsafe { hn_abi::finish(ctx, ()) }
}
static RAISE: &[HostFunction] = &[HostFunction {
    dll: "KERNEL32.dll",
    name: "RaiseException",
    call: raise_exception,
    finished: false,
}];

/// All `api-ms-win-crt-` files are doors to one library, and names are never twice in it.
fn same_library(dll: &str) -> String {
    let dll = dll.to_ascii_lowercase();
    let dll = dll.strip_suffix(".dll").unwrap_or(&dll);
    match dll {
        _ if dll.starts_with("api-ms-win-crt-") => "ucrtbase".into(),
        "xinput1_3" => "xinput1_4".into(),
        _ => dll.into(),
    }
}

type Table = BTreeMap<(String, &'static str), HostFunction>;
static TABLE: Mutex<Table> = Mutex::new(BTreeMap::new());

fn table() -> MutexGuard<'static, Table> {
    let mut table = TABLE.lock().unwrap_or_else(PoisonError::into_inner);
    if table.is_empty() {
        let parts: [&[HostFunction]; 27] = [
            BORROWED,
            UNFINISHED,
            RAISE,
            heap::KERNEL32,
            heap::C_RUNTIME,
            fibers::KERNEL32,
            modules::KERNEL32,
            msvcp::MSVCP140,
            msvcp::THROWS,
            net::WS2_32,
            bcrypt::BCRYPT,
            critical::KERNEL32,
            rsa::BCRYPT,
            sort::UTILITY,
            sort::STRING,
            streams::STREAMS,
            sound_maths::CRT_MATH,
            locks::KERNEL32,
            dinput::DINPUT8,
            hn_math::windows::CRT_MATH,
            hn_audio::XAUDIO2_9REDIST,
            hn_input::xinput::XINPUT1_4,
            hn_input::xinput::XINPUT9_1_0,
            user32::USER32,
            user32::MESSAGE_BOX,
            winmm::WINMM,
            time::KERNEL32,
        ];
        for function in parts.into_iter().flatten() {
            let key = (same_library(function.dll), function.name);
            if table.insert(key, *function).is_some() {
                loud_stop(&format!(
                    "{}!{} is there twice",
                    function.dll, function.name
                ));
            }
        }
    }
    table
}

/// Puts functions of another part in the place of the ones here, or beside them: how the app hands in hn-eh and hn-d3d11,
/// which this crate does not know. Stops if an image is loaded already, because its imports were bound without them.
pub fn provide(functions: &[HostFunction]) {
    if let Some(image) = Loader.images().next() {
        loud_stop(&format!(
            "hn_win32::provide after {} was loaded",
            image.name()
        ));
    }
    if let Some(known) = LIBRARIES.get() {
        let missing = |f: &&HostFunction| {
            let library = same_library(f.dll);
            !known.iter().any(|dll| same_library(dll) == library)
        };
        if let Some(function) = functions.iter().find(missing) {
            loud_stop(&format!(
                "hn_win32::provide of {} after the game asked for a DLL",
                function.dll
            ));
        }
    }
    let mut table = table();
    for function in functions {
        table.insert((same_library(function.dll), function.name), *function);
    }
}

pub fn all_functions() -> Vec<HostFunction> {
    table().values().copied().collect()
}

pub fn find(dll: &str, name: &str) -> Option<HostFunction> {
    let library = same_library(dll);
    let numbered = (library == "ws2_32")
        .then(|| net::by_number(name))
        .flatten();
    let name = numbered.unwrap_or(name);
    let table = table();
    let found = table
        .range((library.clone(), "")..)
        .take_while(|((dll, _), _)| *dll == library);
    found
        .map(|(_, function)| function)
        .find(|function| function.name == name)
        .copied()
}

/// All DLLs, in an order that stays: the game keeps handles made from it.
static LIBRARIES: OnceLock<Vec<&'static str>> = OnceLock::new();
fn libraries() -> &'static [&'static str] {
    LIBRARIES.get_or_init(|| {
        let mut dlls: Vec<&str> = table().values().map(|function| function.dll).collect();
        dlls.sort_unstable();
        dlls.dedup();
        dlls
    })
}
/// A number for a DLL that is part of this program.
pub fn place_of_dll(name: &str) -> Option<usize> {
    let library = same_library(name);
    libraries()
        .iter()
        .position(|dll| same_library(dll) == library)
}
pub fn dll_at(place: usize) -> Option<&'static str> {
    libraries().get(place).copied()
}
