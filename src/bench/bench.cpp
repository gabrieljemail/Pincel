// Headless timing of Pincel's layout and software rasterizer: no window, no GPU, no host program. Builds a screen
// shaped like a game's inventory (a panel, a grid of bordered rounded slots with images, text and tooltips) and times
// Canvas::Draw() for what a real program does between frames.
#include <Pincel/Pincel.hpp>
#include <chrono>
#include <cstdio>
#include <string>
#include <string_view>
#include <vector>

using namespace Pincel;
using Clock = std::chrono::steady_clock;

static double Ms(Clock::time_point from, Clock::time_point to) {
	return std::chrono::duration<double, std::milli>(to - from).count();
}

struct Result { double average; double worst; std::uint64_t redraws; };
struct DrawDataResult {
	double average;
	double worst;
	std::size_t commands;
	std::size_t vertices;
	std::size_t indices;
};

// Runs `step()` then Draw() `iterations` times, timing only Draw().
template <typename Step>
static Result Time(Canvas* canvas, int iterations, Step step) {
	double total = 0, worst = 0;
	std::uint64_t before = canvas->Draw()->version, redraws = 0;
	for (int i = 0; i < iterations; i++) {
		step(i);
		auto start = Clock::now();
		const Texture* texture = canvas->Draw();
		double ms = Ms(start, Clock::now());
		total += ms;
		if (ms > worst) worst = ms;
		if (texture->version != before) redraws++;
		before = texture->version;
	}
	return { total / iterations, worst, redraws };
}

template <typename Step>
static DrawDataResult TimeDrawData(Canvas* canvas, int iterations, Step step) {
	double total = 0, worst = 0;
	DrawDataResult result{};
	for (int i = 0; i < iterations; i++) {
		step(i);
		auto start = Clock::now();
		const DrawData data = canvas->BuildDrawData();
		double ms = Ms(start, Clock::now());
		total += ms;
		if (ms > worst) worst = ms;
		result.commands = data.commands.size();
		result.vertices = data.vertices.size();
		result.indices = data.indices.size();
	}
	result.average = total / iterations;
	result.worst = worst;
	return result;
}

static void Report(const char* name, const Result& r, int iterations) {
	std::printf("  %-44s avg %7.3f ms   worst %7.3f ms   redrew %llu/%d\n", name, r.average, r.worst,
		static_cast<unsigned long long>(r.redraws), iterations);
}

static void ReportDrawData(const char* name, const DrawDataResult& r) {
	std::printf("  %-44s avg %7.3f ms   worst %7.3f ms   %zu commands, %zu vertices, %zu indices\n",
		name, r.average, r.worst, r.commands, r.vertices, r.indices);
}

int main() {
	Pincel::Init();
	const std::string_view version = Pincel::Version();
	std::printf("Pincel %.*s\n", static_cast<int>(version.size()), version.data());

	struct Size { std::uint32_t w, h; };
	struct Variant { const char* name; bool images; bool text; };
	for (Variant variant : { Variant{"everything", true, true}, Variant{"no images", false, true}, Variant{"no text", true, false}, Variant{"boxes only", false, false} }) {
	std::printf("%s=== %s ===", std::string(1, char(10)).c_str(), variant.name);
	for (Size size : { Size{1366, 768} }) {
		Canvas* canvas = Pincel::GetCanvas();
		canvas->SetBackground(Color::Hex("#000000", 0.0f));
		canvas->SetForeground(Color::Hex("#f7f7f7"));
		Element root = canvas->Root();
		root.RemoveChildren();
		canvas->SetSize(size.w, size.h);

		// An inventory-like panel.
		Element panel = root.AddStack();
		panel.SetSize(700, 0).SetPadding(16).SetBackground(Color::Hex("#2b2b2b")).SetBorder(3, Color::Hex("#555555")).SetCornerRadius(12);
		if (variant.text) panel.AddText("Inventory").SetFontSize(22).SetFontWeight(FontWeight::Bold);

		std::vector<std::uint8_t> icon(64 * 64 * 4);
		// Like a real item icon: a sprite that is fully opaque in the middle and fully transparent around it.
		for (std::size_t y = 0; y < 64; y++) {
			for (std::size_t x = 0; x < 64; x++) {
				std::uint8_t* p = &icon[(y * 64 + x) * 4];
				bool inside = x >= 6 && x < 58 && y >= 6 && y < 58;
				p[0] = static_cast<std::uint8_t>(x * 4); p[1] = static_cast<std::uint8_t>(y * 4); p[2] = 120; p[3] = inside ? 255 : 0;
			}
		}
		std::vector<Element> slots;
		for (int row = 0; row < 4; row++) {
			Element line = panel.AddStack(Orientation::Horizontal);
			for (int column = 0; column < 9; column++) {
				Element slot = line.AddStack();
				slot.SetSize(64, 64).SetMargin(2).SetBackground(Color::Hex("#8b8b8b")).SetBorder(2, Color::Hex("#373737")).SetCornerRadius(4);
				slot.SetTransition(0.1f, Easing::EaseOut);
				if (variant.images) if (auto image = slot.AddImage(icon.data(), 64, 64)) image->SetSize(48, 48).SetImageFilter(ImageFilter::Nearest);
				if (variant.text) slot.AddText(std::to_string(row * 9 + column)).SetFontSize(12);
				slots.push_back(slot);
			}
		}
		Element tooltip = root.AddStack();
		tooltip.SetPosition(Position::Fixed).SetInsets({.left = 800, .top = 100}).SetPadding(8).SetBackground(Color::Hex("#100010", 0.9f))
			.SetBorder(2, Color::Hex("#5000aa")).SetCornerRadius(6);
		Element tooltipText = tooltip.AddText("Diamond Sword");
		tooltip.AddText("Attack Damage: 7").SetFontSize(14).SetForeground(Color::Hex("#aaaaaa"));

		std::printf("\n%ux%u, %zu slots (%zu elements' worth of images, text and boxes)\n", size.w, size.h, slots.size(), slots.size() * 3);

		const int N = 100;
		auto cold = Clock::now();
		canvas->Draw();
		std::printf("  %-44s %7.3f ms\n", "first Draw (cold: layout, fonts, raster)", Ms(cold, Clock::now()));

		Report("nothing changed", Time(canvas, N, [](int) {}), N);
		Report("one slot's background changes", Time(canvas, N, [&](int i) {
			slots[0].SetBackground(i % 2 ? Color::Hex("#c0c0c0") : Color::Hex("#8b8b8b"));
		}), N);
		Report("tooltip text changes", Time(canvas, N, [&](int i) { tooltipText.SetText("Diamond Sword " + std::to_string(i)); }), N);
		Report("tooltip moves (Fixed inset changes)", Time(canvas, N, [&](int i) {
			tooltip.SetInsets({.left = 800 + (i % 50), .top = 100 + (i % 50)});
		}), N);
		Report("scrolling the page", Time(canvas, N, [&](int i) { root.SetScroll(0, i % 40); }), N);

		// A hover fade on a slot, running its transition for real (the clock advances between frames).
		double now = 1000.0;
		Report("a slot fading (transition running)", Time(canvas, N, [&](int i) {
			now += 1.0 / 60.0;
			canvas->SetTime(now);
			slots[5].SetBackground(i / 10 % 2 ? Color::Hex("#c0c0c0") : Color::Hex("#8b8b8b"));
		}), N);

		Report("window resized by 1px each frame", Time(canvas, N, [&](int i) { canvas->SetSize(size.w + (i % 2), size.h); }), N);
		canvas->SetSize(size.w, size.h);
		ReportDrawData("command path (unchanged)", TimeDrawData(canvas, N, [](int) {}));
		ReportDrawData("command path (tooltip text changes)", TimeDrawData(canvas, N, [&](int i) {
			tooltipText.SetText("Command path " + std::to_string(i));
		}));
	}
	}
	return 0;
}
