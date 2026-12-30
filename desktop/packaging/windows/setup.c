#define UNICODE
#define _UNICODE
#include <windows.h>
#include <wchar.h>

#define IDR_MSI 101

int WINAPI wWinMain(HINSTANCE hInst, HINSTANCE hPrev, LPWSTR lpCmd, int nShow) {
    (void)hPrev;
    (void)lpCmd;
    (void)nShow;

    HRSRC res = FindResourceW(hInst, MAKEINTRESOURCEW(IDR_MSI), RT_RCDATA);
    if (!res) {
        MessageBoxW(NULL, L"Встроенный пакет установки не найден.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 1;
    }
    DWORD size = SizeofResource(hInst, res);
    HGLOBAL loaded = LoadResource(hInst, res);
    if (!loaded || size == 0) {
        MessageBoxW(NULL, L"Не удалось прочитать встроенный пакет установки.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 2;
    }
    const void *data = LockResource(loaded);
    if (!data) {
        MessageBoxW(NULL, L"Не удалось загрузить пакет установки.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 3;
    }

    WCHAR tmpDir[MAX_PATH];
    if (!GetTempPathW(MAX_PATH, tmpDir)) {
        MessageBoxW(NULL, L"Не найден временный каталог.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 4;
    }
    WCHAR msiPath[MAX_PATH];
    swprintf(msiPath, MAX_PATH, L"%sbypass-tunnel-setup-%lu.msi", tmpDir, (unsigned long)GetCurrentProcessId());

    HANDLE f = CreateFileW(msiPath, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        MessageBoxW(NULL, L"Не удалось записать временный MSI-файл.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 5;
    }
    DWORD written = 0;
    BOOL ok = WriteFile(f, data, size, &written, NULL);
    CloseHandle(f);
    if (!ok || written != size) {
        DeleteFileW(msiPath);
        MessageBoxW(NULL, L"Ошибка записи временного MSI-файла.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 6;
    }

    WCHAR cmdLine[MAX_PATH * 2];
    swprintf(cmdLine, MAX_PATH * 2, L"msiexec.exe /i \"%s\"", msiPath);

    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    ZeroMemory(&pi, sizeof(pi));
    si.cb = sizeof(si);

    DWORD exitCode = 0;
    if (!CreateProcessW(NULL, cmdLine, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        DeleteFileW(msiPath);
        MessageBoxW(NULL, L"Не удалось запустить msiexec.exe.", L"Bypass Tunnel Setup", MB_ICONERROR);
        return 7;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    GetExitCodeProcess(pi.hProcess, &exitCode);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);

    DeleteFileW(msiPath);
    return (int)exitCode;
}
