#include "NotesApp.hpp"
#include <combaseapi.h>
#include <windows.h>
#include <shobjidl_core.h>

namespace {

std::string ToUtf8(const std::wstring& wide) {
	if (wide.empty()) return "";
	int sizeNeeded = WideCharToMultiByte(CP_UTF8, 0, wide.c_str(), -1, nullptr, 0, nullptr, nullptr);
	if (sizeNeeded <= 0) return "";
	std::string result(sizeNeeded - 1, 0);
	WideCharToMultiByte(CP_UTF8, 0, wide.c_str(), -1, &result[0], sizeNeeded, nullptr, nullptr);
	return result;
}

// Shows the Open or Save dialog (they share IFileDialog) and returns the chosen path as UTF-8, or "" if cancelled.
std::string ShowDialog(bool save) {
	std::wstring path; // Copied out: the dialog's own buffer is freed below.

	HRESULT hr = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
	if (FAILED(hr)) return "";

	IFileDialog* dialog = nullptr;
	hr = CoCreateInstance(save ? CLSID_FileSaveDialog : CLSID_FileOpenDialog, NULL, CLSCTX_ALL,
	                      save ? IID_IFileSaveDialog : IID_IFileOpenDialog, reinterpret_cast<void**>(&dialog));

	if (SUCCEEDED(hr)) {
		COMDLG_FILTERSPEC fileTypes[] = {
			{ L"Text Files", L"*.txt" },
			{ L"Markdown Files", L"*.md" },
			{ L"All Files", L"*.*" }
		};
		dialog->SetFileTypes(ARRAYSIZE(fileTypes), fileTypes);
		if (save) dialog->SetDefaultExtension(L"txt"); // Added when the name typed has none.

		hr = dialog->Show(NULL);
		if (SUCCEEDED(hr)) {
			IShellItem* item = nullptr;
			if (SUCCEEDED(dialog->GetResult(&item))) {
				PWSTR filePath = nullptr;
				if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &filePath))) {
					path = filePath;
					CoTaskMemFree(filePath);
				}
				item->Release();
			}
		}
		dialog->Release();
	}

	CoUninitialize();
	return ToUtf8(path);
}

} // namespace

std::string NotesApp::ShowFilePicker() { return ShowDialog(false); }
std::string NotesApp::ShowSaveDialog() { return ShowDialog(true); }
