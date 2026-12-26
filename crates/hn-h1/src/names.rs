// Release inventory, checked against games-prep/inventory.json.
pub static DELTA:&[HostFunction]=names!{
  "advapi32.dll": "AddAccessAllowedAce", "GetLengthSid", "GetUserNameA", "GetUserNameW", "InitializeAcl", "InitializeSecurityDescriptor", "IsValidSecurityDescriptor", "LookupAccountNameA", "RegEnumKeyA", "RegOpenKeyA", "SetFileSecurityA", "SetSecurityDescriptorOwner", "SetSecurityDescriptorSacl";
  "api-ms-win-crt-convert-l1-1-0.dll": "_itoa", "_itoa_s", "_itow", "_strtoi64", "_strtoui64", "_ui64tow_s", "_wcstoui64", "_wtoi", "atol", "strtod", "wcstod", "wcstombs_s";
  "api-ms-win-crt-filesystem-l1-1-0.dll": "_access", "_chmod", "_findclose", "_findfirst64i32", "_findnext64i32", "_fstat64i32", "_fullpath", "_mkdir", "_splitpath", "_wremove", "_wstat64";
  "api-ms-win-crt-heap-l1-1-0.dll": "_recalloc";
  "api-ms-win-crt-locale-l1-1-0.dll": "localeconv", "setlocale";
  "api-ms-win-crt-math-l1-1-0.dll": "_isnan", "acos", "asin", "atan", "atan2", "ceil", "cos", "exp", "frexp", "log10", "log2f", "lroundf", "modf", "modff", "tan";
  "api-ms-win-crt-runtime-l1-1-0.dll": "_crt_at_quick_exit", "_wperror", "strerror";
  "api-ms-win-crt-stdio-l1-1-0.dll": "__stdio_common_vfprintf_s", "__stdio_common_vfscanf", "__stdio_common_vfwprintf", "__stdio_common_vfwprintf_s", "__stdio_common_vsnprintf_s", "_fileno", "_fseeki64", "_ftelli64", "_getws_s", "_putws", "_setmode", "_wfdopen", "_wfopen", "_wfopen_s", "_wfreopen", "_wtmpnam", "feof", "ferror", "fgetwc", "fgetws", "fputwc", "fputws", "putchar", "puts", "rewind", "ungetwc";
  "api-ms-win-crt-string-l1-1-0.dll": "_strlwr", "_wcsicoll", "_wcslwr", "_wcsupr", "isalnum", "isprint", "iswcntrl", "iswgraph", "iswlower", "iswprint", "iswpunct", "iswupper", "iswxdigit", "isxdigit", "strcat_s", "strtok", "toupper", "towupper", "wcscat_s", "wcscoll", "wcscspn", "wcsncat", "wcsncpy", "wcspbrk", "wcsspn", "wcstok", "wcsxfrm";
  "api-ms-win-crt-time-l1-1-0.dll": "_difftime64", "_ftime64", "_localtime64", "_tzset", "_wasctime", "_wctime64", "strftime";
  "api-ms-win-crt-utility-l1-1-0.dll": "bsearch";
  "comctl32.dll": "#17", "InitCommonControlsEx";
  "comdlg32.dll": "ChooseColorA", "GetOpenFileNameA", "GetSaveFileNameA";
  "d3d11.dll": "D3D11CreateDeviceAndSwapChain";
  "d3d9.dll": "D3DPERF_EndEvent", "D3DPERF_SetMarker";
  "dbghelp.dll": "MiniDumpWriteDump", "UnDecorateSymbolName";
  "dxgi.dll": "CreateDXGIFactory";
  "gdi32.dll": "DPtoLP", "GetMapMode", "GetPixel", "GetStockObject", "SetBkMode", "SetMapMode", "SetStretchBltMode", "SetTextColor", "StretchBlt", "TextOutA";
  "kernel32.dll": "AttachConsole", "CancelIo", "CopyFileA", "CreateDirectoryW", "CreateEventExA", "CreateFiber", "CreateMutexExA", "CreateWaitableTimerA", "DecodePointer", "DeleteFileW", "DeviceIoControl", "DisableThreadLibraryCalls", "ExitProcess", "FormatMessageW", "FreeConsole", "GetComputerNameA", "GetConsoleWindow", "GetCurrentDirectoryW", "GetDateFormatA", "GetDiskFreeSpaceExA", "GetDriveTypeA", "GetExitCodeThread", "GetFileAttributesW", "GetFileSize", "GetFileTime", "GetFullPathNameA", "GetOverlappedResult", "GetProcessAffinityMask", "GetStartupInfoW", "GetTempPathA", "GetThreadContext", "GetThreadLocale", "GetTickCount64", "GetTimeFormatA", "GetTimeZoneInformation", "GetVersionExA", "GetWindowsDirectoryA", "GlobalFree", "GlobalReAlloc", "GlobalSize", "InitOnceExecuteOnce", "InitializeCriticalSectionEx", "LocalAlloc", "LocaleNameToLCID", "OpenEventA", "OpenFile", "OutputDebugStringW", "ResumeThread", "SetCurrentDirectoryA", "SetDllDirectoryA", "SetErrorMode", "SetFileAttributesW", "SetFileTime", "SetThreadAffinityMask", "SetThreadLocale", "SetWaitableTimer", "SuspendThread", "WriteConsoleA";
  "msvcp140.dll": "?_Xout_of_range@std@@YAXPEBD@Z";
  "ole32.dll": "CoInitialize";
  "shell32.dll": "SHBrowseForFolderA", "SHGetPathFromIDListA", "ShellExecuteA";
  "user32.dll": "AdjustWindowRectEx", "CharLowerBuffA", "CheckDlgButton", "CreateDialogParamA", "DefWindowProcA", "DeleteMenu", "DestroyWindow", "DialogBoxParamA", "DispatchMessageA", "EnableWindow", "EndDialog", "EnumDisplaySettingsA", "EnumThreadWindows", "FillRect", "GetAsyncKeyState", "GetDC", "GetDlgItem", "GetDlgItemInt", "GetDlgItemTextA", "GetDoubleClickTime", "GetMessageA", "GetSystemMenu", "GetSystemMetrics", "GetWindowLongA", "GetWindowLongPtrA", "InvalidateRect", "IsDlgButtonChecked", "KillTimer", "LoadCursorA", "LoadImageA", "MapWindowPoints", "MessageBeep", "MoveWindow", "MsgWaitForMultipleObjects", "PeekMessageA", "PostMessageA", "RegisterClassA", "SendDlgItemMessageA", "SendMessageA", "SetCursor", "SetDlgItemInt", "SetDlgItemTextA", "SetFocus", "SetForegroundWindow", "SetTimer", "SetWindowLongA", "SetWindowLongPtrA", "SetWindowTextA", "ShowCursor", "SwitchToThisWindow", "SystemParametersInfoA", "TranslateMessage", "UnregisterClassA", "UpdateWindow", "WaitMessage";
  "vcruntime140.dll": "__intrinsic_setjmp", "longjmp", "wcsrchr";
  "wininet.dll": "InternetQueryOptionA";
  "winmm.dll": "mciSendCommandA", "waveInGetDevCapsA", "waveOutGetDevCapsA";
  "ws2_32.dll": "WSAAccept", "WSAAsyncGetHostByName", "WSACancelAsyncRequest", "WSAConnect", "WSAHtonl", "WSAHtons", "WSANtohl", "WSANtohs", "WSARecv", "WSARecvFrom", "WSASend", "WSASendTo", "WSASocketA", "getnameinfo", "getpeername", "getsockname", "inet_ntoa", "inet_pton";
  "wsock32.dll": "WSAAsyncSelect", "accept", "connect", "gethostbyaddr", "gethostname", "ntohs", "recv", "recvfrom", "send", "sendto", "shutdown", "socket";
};
static FMOD_EXTRA:&[HostFunction]=names!{
  "kernel32.dll": "CompareStringW", "EnumSystemLocalesW", "ExitThread", "FileTimeToSystemTime", "FindFirstFileExA", "FindFirstFileExW", "FreeEnvironmentStringsW", "FreeLibraryAndExitThread", "GetACP", "GetCPInfo", "GetCommandLineA", "GetCommandLineW", "GetConsoleCP", "GetConsoleMode", "GetDateFormatW", "GetDriveTypeW", "GetEnvironmentStringsW", "GetFullPathNameW", "GetLocaleInfoW", "GetOEMCP", "GetStringTypeW", "GetTimeFormatW", "GetUserDefaultLCID", "HeapReAlloc", "HeapSize", "IsValidCodePage", "IsValidLocale", "LCMapStringW", "LoadLibraryExW", "ReadConsoleW", "RtlPcToFileHeader", "RtlUnwindEx", "SetConsoleCtrlHandler", "SetCurrentDirectoryW", "SetEnvironmentVariableA", "SetEnvironmentVariableW", "SetStdHandle", "SystemTimeToTzSpecificLocalTime", "WriteConsoleW";
  "vcruntime140.dll": "__vcrt_InitializeCriticalSectionEx";
  "wsock32.dll": "WSAAsyncGetHostByName", "WSACancelAsyncRequest", "WSACleanup", "WSAGetLastError", "WSAStartup", "__WSAFDIsSet", "bind", "closesocket", "htonl", "htons", "inet_addr", "inet_ntoa", "ioctlsocket", "listen", "ntohl", "select";
};
pub const BINK:&[&str]=&["BinkGetSummary","BinkGetTrackID","BinkOpenDirectSound","BinkPause","BinkSetSoundSystem","BinkSetWillLoop","BinkShouldSkip"];

// The prep inventory expands Winsock ordinals. hn-image preserves their
// literal spellings. Both must hit the same exact named refusal. hn-win32
// already resolves the other ws2_32 numbers to its offline implementations.
static ORDINALS: &[(&str, &str, &str)] = &[
    ("ws2_32.dll","#5","getpeername"),
    ("ws2_32.dll","#6","getsockname"),
    ("ws2_32.dll","#12","inet_ntoa"),
    ("ws2_32.dll","#103","WSAAsyncGetHostByName"),
    ("ws2_32.dll","#108","WSACancelAsyncRequest"),
    ("wsock32.dll","#1","accept"),
    ("wsock32.dll","#2","bind"),
    ("wsock32.dll","#3","closesocket"),
    ("wsock32.dll","#4","connect"),
    ("wsock32.dll","#8","htonl"),
    ("wsock32.dll","#9","htons"),
    ("wsock32.dll","#10","inet_addr"),
    ("wsock32.dll","#11","inet_ntoa"),
    ("wsock32.dll","#12","ioctlsocket"),
    ("wsock32.dll","#13","listen"),
    ("wsock32.dll","#14","ntohl"),
    ("wsock32.dll","#15","ntohs"),
    ("wsock32.dll","#16","recv"),
    ("wsock32.dll","#17","recvfrom"),
    ("wsock32.dll","#18","select"),
    ("wsock32.dll","#19","send"),
    ("wsock32.dll","#20","sendto"),
    ("wsock32.dll","#22","shutdown"),
    ("wsock32.dll","#23","socket"),
    ("wsock32.dll","#51","gethostbyaddr"),
    ("wsock32.dll","#57","gethostname"),
    ("wsock32.dll","#101","WSAAsyncSelect"),
    ("wsock32.dll","#103","WSAAsyncGetHostByName"),
    ("wsock32.dll","#108","WSACancelAsyncRequest"),
    ("wsock32.dll","#111","WSAGetLastError"),
    ("wsock32.dll","#115","WSAStartup"),
    ("wsock32.dll","#116","WSACleanup"),
    ("wsock32.dll","#151","__WSAFDIsSet"),
];
