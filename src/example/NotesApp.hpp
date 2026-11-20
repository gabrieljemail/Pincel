#pragma once
#ifndef NOTES_APP_H
#define NOTES_APP_H

#include <iostream>
#include <fstream>
#include <filesystem>
#include <string>
#include <vector>
#include <functional>
#include <Pincel/Element.hpp>
#include <Pincel/Window.hpp>
#include <Pincel/Elements/Menu.hpp>

using namespace Pincel;

namespace NotesApp {

// `inline` so that every file including this header shares one variable instead of defining its own.
inline std::string currentFilePath = "";
inline std::string currentFilename = "";
inline std::string contentBuffer   = "";
inline bool modified = false;
inline bool ctxMenuOpen = false;

inline constexpr std::uint16_t titlebarHeight = 44;

struct TitlebarElement {
	std::string label;
	std::function<void()> action;
};

// Defined in a different C++ file to avoid leaking <windows.h> to other files.
std::string ShowFilePicker();
// The Save As dialog: lets the user type a name that doesn't exist yet. Returns "" if cancelled.
std::string ShowSaveDialog();

void OpenFile();
void SaveFile();
void CopyToClipboard(const std::string& text);

inline const TitlebarElement titlebarElements[] = {
	TitlebarElement {"Open", OpenFile},
	TitlebarElement {"Save", SaveFile},
};

inline std::optional<Element> titlebarElement;
inline std::optional<Element> inputElement;
inline std::optional<Menu> ctxMenuElement;

void CreateTitlebar(Element* root);
void CreateInput(Element* root, Window* window);
void CreateContextMenu(Element* root);

// Call once per frame (Window::SetFrameCallback), with the window's size so the input can fill what the titlebar leaves.
void Update(Window* window);

} // namespace NotesApp

#endif
