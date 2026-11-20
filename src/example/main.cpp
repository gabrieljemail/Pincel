#include <Pincel/Pincel.hpp>
#include <Pincel/Window.hpp>
#include <iostream>
#include <memory>
#include <thread>
#include "NotesApp.hpp"

using namespace Pincel;

int main() {
	Pincel::Init();
	std::cout << "Pincel " << Pincel::Version() << std::endl;

	std::unique_ptr<Pincel::Window> window = Pincel::CreateWindow({.title = "Pincel Notes"});
	if (!window) {
		std::cerr << "[ERROR] CreateWindow failed: " << Pincel::LastError() << std::endl;
		return -1;
	}

	Canvas* canvas = window->GetCanvas();
	Element root = canvas->Root();
	root.SetGap(0);
	root.SetPadding(0);
	root.SetBackground(Color::Hex("#1f1f1f"));

	NotesApp::CreateTitlebar(&root);
	NotesApp::CreateInput(&root, window.get());
	NotesApp::CreateContextMenu(&root);

	// Pincel is polled, so clicks and typing are read once per frame instead of arriving as callbacks.
	window->SetFrameCallback([&] { NotesApp::Update(window.get()); });

	window->Run();
	return 0;
}
