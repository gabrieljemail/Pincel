#pragma once
#ifndef PINCEL_ELEMENT_MENU
#define PINCEL_ELEMENT_MENU

#include <string>
#include <vector>
#include <Pincel/Canvas.hpp>
#include <Pincel/Element.hpp>

namespace Pincel {

/// A custom element that represents a menu overlay, like a context menu or menubar options, that contains
/// buttons and separators.
class Menu {
public:
	Menu() = default;

	explicit Menu(Element parent) {
		// A Menu is a Fixed Vertical Stack that stays out of the parent's layout flow
		container = parent.AddStack(Orientation::Vertical);
		container.SetPosition(Position::Fixed)
		         .SetVisible(false)
		         .SetBackground(Color::Hex("#2b2b2b"))
		         .SetBorder(1, Color::Hex("#4a4a4a"))
		         .SetCornerRadius(6)
		         .SetPadding(4)
		         .SetGap(4);
	}

	/// Adds a button item to the menu and returns the created button Element.
	Element AddItem(const std::string& label) {
		Element btn = container.AddButton(label);
		btn.SetSize(0, 28) // Auto width, 28px height
		   .SetPadding(4, 12, 4, 12)
		   .SetAlign(Align::Start, Align::Center);
		return btn;
	}

	/// Shows the menu at the specified absolute canvas (x, y) coordinates.
	void OpenAt(int x, int y) {
		container.SetInsets(Insets{ .left = x, .top = y })
		         .SetVisible(true);
	}

	/// Hides the menu.
	void Close() {
		container.SetVisible(false);
	}

	/// Toggles the menu at the given canvas position.
	void ToggleAt(int x, int y) {
		if (IsOpen()) {
			Close();
		} else {
			OpenAt(x, y);
		}
	}

	bool IsOpen() const {
		return container.IsValid() && container.GetRect().w > 0; // Or track visibility state internally
	}

	/// Direct access to the underlying Pincel::Element handle.
	Element GetElement() const { return container; }

private:
	Element container;
};

} // namespace Pincel

#endif
