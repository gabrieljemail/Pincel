#include "NotesApp.hpp"
#include <windows.h>
#include <cmath>
#include "Pincel/Input.hpp"

namespace NotesApp {

void OpenFile() {
	// Read the selected file.
	std::string selectedPath = ShowFilePicker();
	std::ifstream fileStream(selectedPath, std::ios::in | std::ios::binary);
	if (!fileStream.is_open()) {
		std::cerr << "Failed to read selected file; pick another one or try again." << std::endl;
		return;
	}

	contentBuffer.assign((std::istreambuf_iterator<char>(fileStream)), std::istreambuf_iterator<char>());
	// Quick sanity check: is the file way too big?
	if (contentBuffer.length() >= 0xFFFFFFFF) {
		std::cerr << "The file you gave me is way too big! Try something smaller than 0xFFFFFFFF" << std::endl;
		return;
	}

	// This is down here in case something failed.
	const std::filesystem::path path = selectedPath;
	currentFilePath = path.string();
	currentFilename = path.filename().string();

	if (inputElement) inputElement->SetText(contentBuffer);
	modified = false;
}

void SaveFile() {
	// If there isn't a path yet, prompt for selection.
	if (currentFilePath.length() == 0) {
		const std::string selectedPath = ShowSaveDialog();
		if (selectedPath.empty()) return; // Cancelled.
		const std::filesystem::path path = selectedPath;
		currentFilePath = path.string();
		currentFilename = path.filename().string();
	}

	// Write the file.
	std::ofstream fileStream(currentFilePath, std::ios::out | std::ios::binary);
	if (!fileStream.is_open()) {
		std::cerr << "Failed to open target file; pick a different path or try again." << std::endl;
		return;
	}

	fileStream.write(contentBuffer.c_str(), contentBuffer.size());

	modified = false;
}

void CopyToClipboard(const std::string &text) {
	if (!OpenClipboard(nullptr)) return;
    if (!EmptyClipboard()) { CloseClipboard(); return; }

    size_t sizeInBytes = text.length() + 1; // 1 byte per char + null terminator
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, sizeInBytes);
    if (hMem == nullptr) { CloseClipboard(); return; }

    char* pMem = static_cast<char*>(GlobalLock(hMem));
    if (pMem == nullptr) { GlobalFree(hMem); CloseClipboard(); return; }

    strcpy_s(pMem, sizeInBytes, text.c_str());
    GlobalUnlock(hMem);

    if (SetClipboardData(CF_TEXT, hMem) == nullptr) {
        GlobalFree(hMem);
        CloseClipboard();
        return;
    }

    CloseClipboard();
    return;
}

void CreateTitlebar(Element* root) {
	titlebarElement = root->AddStack(Orientation::Horizontal);
	titlebarElement->SetBackground(Color::Hex("#2c2c2c"));
	titlebarElement->SetForeground(Color::Hex("#f7f7f7"));
	titlebarElement->SetBorder(1, Color::Hex("#4a4a4a"));
	titlebarElement->SetPadding(8);
	titlebarElement->SetGap(8);

	titlebarElement->SetSize(0, titlebarHeight);
	for (const TitlebarElement& child : titlebarElements) {
		Element el = titlebarElement->AddButton(child.label);
		el.OnClick(child.action);
		el.SetBackground(Color::Hex("#363636"));
		el.SetHoverBackground(Color::Hex("#4a4a4a"));
		el.SetPressedBackground(Color::Hex("#595959"));
		el.SetBorder(1, Color::Hex("#4a4a4a"));
		el.SetPadding(4, 8, 4, 8);
		el.SetFontSize(14);
		el.SetTransition(0.15);
		el.SetCornerRadius(8);
	}
}

void CreateInput(Element* root, Window* window) {
	inputElement = root->AddInput(InputKind::Multiline);
	inputElement->SetBackground(Color::Hex("#1f1f1f"));
	inputElement->SetForeground(Color::Hex("#f7f7f7"));
	inputElement->SetOverflow(Overflow::Scroll);
	inputElement->SetInputWrap(true);
	inputElement->SetPadding(4);
	inputElement->SetFontFamily(FontFamily::Mono);
	inputElement->SetText(contentBuffer);
	inputElement->OnClick([window]() {
		if (!ctxMenuOpen && ctxMenuElement.has_value()) {
			const MouseInput& mouse = window->GetMouseInput();
			if (!std::isfinite(mouse.x) || !std::isfinite(mouse.y)) return;
			// The mouse is in physical pixels, and the menu is placed in logical ones.
			const float scale = window->Scale();
			int cx = static_cast<int>(mouse.x / scale);
			int cy = static_cast<int>(mouse.y / scale);
			ctxMenuElement->OpenAt(cx, cy);
			ctxMenuOpen = true;
		}
	}, MouseButton::Right);
}

void CreateContextMenu(Element* root) {
	ctxMenuElement = Menu(*root);
	Element ctxMenuRawEl = ctxMenuElement->GetElement();
	ctxMenuRawEl.SetBackground(Color::Hex("#2c2c2c"));
	ctxMenuRawEl.SetBorder(1, Color::Hex("#4a4a4a"));
	ctxMenuRawEl.SetForeground(Color::Hex("#f7f7f7"));
	ctxMenuRawEl.SetCornerRadius(8);

	Element copyBtn  = ctxMenuElement->AddItem("Copy Everything");
	copyBtn.SetBackground(Color::Hex("#2c2c2c"));
	copyBtn.SetHoverBackground(Color::Hex("#0060cb"));
	copyBtn.SetPressedBackground(Color::Hex("#2282ed"));
	copyBtn.SetTransition(0.1, Easing::Linear);
	copyBtn.OnClick([&]() { CopyToClipboard(inputElement->GetText()); });
}

void Update(Window* window) {
	// Elements are sized in logical pixels, which are the window's pixels divided by the display scale.
	const int32_t windowWidth = window->LogicalWidth();
	const int32_t windowHeight = window->LogicalHeight();

	// Pincel is polled: each flag below is true for the one frame after the user did it, so read them every frame.
	if (inputElement) {
		inputElement->SetSize(static_cast<std::uint16_t>(windowWidth),
		                      static_cast<std::uint16_t>(windowHeight > titlebarHeight ? windowHeight - titlebarHeight : 0));
		if (inputElement->InputChanged()) {
			contentBuffer = inputElement->GetText();
			modified = true;
		}
	}

	if (titlebarElement) titlebarElement->SetSize(static_cast<std::uint16_t>(windowWidth), titlebarHeight);

	// Is there a context menu open that should be closed?
	if (ctxMenuElement && ctxMenuOpen && window->GetCanvas()->Root().WasClicked()) {
		ctxMenuElement->Close();
		ctxMenuOpen = false;
	}
}

} // namespace NotesApp
