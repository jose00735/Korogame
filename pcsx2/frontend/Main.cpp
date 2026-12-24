// SPDX-License-Identifier: GPL-3.0+
// Korogame frontend for PCSX2. Based on pcsx2-gsrunner, (c) PCSX2 Dev Team.
//
// Has no interface of its own. Korogame starts it with a private Wayland
// connection, shows the surface inside its own screen, sends one command per
// line on stdin and reads one JSON object per line from stdout.
// LLM-assisted code, local to Korogame: not for submission to PCSX2.

#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <csignal>
#include <cstdio>
#include <deque>
#include <mutex>
#include <sstream>
#include <thread>
#include <unistd.h>
#include <SDL3/SDL_keyboard.h>
#include <wayland-client.h>

#include "fmt/format.h"
#include "common/Console.h"
#include "common/CrashHandler.h"
#include "common/Error.h"
#include "common/FileSystem.h"
#include "common/Path.h"
#include "common/ProgressCallback.h"
#include "common/StringUtil.h"
#include "pcsx2/PrecompiledHeader.h"
#include "pcsx2/Achievements.h"
#include "pcsx2/CDVD/CDVD.h"
#include "pcsx2/GS.h"
#include "pcsx2/GameList.h"
#include "pcsx2/Host.h"
#include "pcsx2/INISettingsInterface.h"
#include "pcsx2/ImGui/FullscreenUI.h"
#include "pcsx2/ImGui/ImGuiFullscreen.h"
#include "pcsx2/ImGui/ImGuiManager.h"
#include "pcsx2/Input/InputManager.h"
#include "pcsx2/MTGS.h"
#include "pcsx2/PerformanceMetrics.h"
#include "pcsx2/SIO/Pad/Pad.h"
#include "pcsx2/VMManager.h"
#include "svnrev.h"

static std::unique_ptr<INISettingsInterface> s_settings;
static FILE* s_out = nullptr;
static std::mutex s_out_mutex;

static std::mutex s_queue_mutex;
static std::condition_variable s_queue_cv;
static std::deque<std::function<void()>> s_queue;
static std::thread::id s_cpu_thread;
static std::atomic_bool s_quit{false};

static wl_display* s_display = nullptr;
static wl_compositor* s_compositor = nullptr;
static wl_surface* s_surface = nullptr;
static std::atomic<u32> s_width{1920}, s_height{1080};
static std::atomic<float> s_refresh{60.0f};

static std::string Json(const std::string_view s)
{
	std::string r = "\"";
	for (const char c : s)
	{
		if (c == '"' || c == '\\')
			(r += '\\') += c;
		else if (static_cast<unsigned char>(c) < 0x20)
			r += fmt::format("\\u{:04x}", static_cast<unsigned>(c));
		else
			r += c;
	}
	return r + '"';
}

static void Emit(const std::string& line)
{
	std::lock_guard lock(s_out_mutex);
	std::fprintf(s_out, "%s\n", line.c_str());
	std::fflush(s_out);
}
static void EmitEvent(const char* name) { Emit(fmt::format("{{\"event\":\"{}\"}}", name)); }
static void EmitText(const char* name, const std::string_view text)
{
	Emit(fmt::format("{{\"event\":\"{}\",\"text\":{}}}", name, Json(text)));
}

static void DrainQueue()
{
	std::unique_lock lock(s_queue_mutex);
	while (!s_queue.empty())
	{
		auto fn = std::move(s_queue.front());
		s_queue.pop_front();
		lock.unlock();
		fn();
		lock.lock();
	}
}

static bool ConnectWayland()
{
	s_display = wl_display_connect(nullptr);
	if (!s_display)
		return false;
	static const wl_registry_listener listener = {
		[](void*, wl_registry* reg, uint32_t name, const char* iface, uint32_t version) {
			if (std::string_view(iface) == "wl_compositor")
				s_compositor = static_cast<wl_compositor*>(
					wl_registry_bind(reg, name, &wl_compositor_interface, std::min(version, 4u)));
		},
		[](void*, wl_registry*, uint32_t) {}};
	wl_registry_add_listener(wl_display_get_registry(s_display), &listener, nullptr);
	wl_display_roundtrip(s_display);
	if (!s_compositor)
		return false;
	s_surface = wl_compositor_create_surface(s_compositor);
	wl_display_flush(s_display);
	return s_surface != nullptr;
}

static bool InitializeConfig(const std::vector<std::pair<std::string, std::string>>& overrides)
{
	EmuFolders::SetAppRoot();
	if (!EmuFolders::SetResourcesDirectory())
	{
		EmitText("error", "PCSX2's resources folder is missing");
		return false;
	}
	// PCSX2 creates its own folder, but not the one above it.
	if (const char* base = std::getenv("XDG_CONFIG_HOME"))
		FileSystem::CreateDirectoryPath(base, true);
	Error dir_error;
	if (!EmuFolders::SetDataDirectory(&dir_error))
	{
		EmitText("error", dir_error.GetDescription());
		return false;
	}
	CrashHandler::SetWriteDirectory(EmuFolders::DataRoot);

	const char* error;
	if (!VMManager::PerformEarlyHardwareChecks(&error))
	{
		EmitText("error", error);
		return false;
	}

	const std::string font = EmuFolders::GetOverridableResourcePath("fonts/Roboto-Regular.ttf");
	static const auto font_data = FileSystem::MapBinaryFileForRead(font.c_str());
	if (font_data.empty())
	{
		EmitText("error", "PCSX2's font is missing");
		return false;
	}
	ImGuiManager::FontInfo fi{};
	fi.data = font_data;
	std::vector<ImGuiManager::FontInfo> fonts{fi};
	ImGuiManager::SetFonts(std::move(fonts));

	const std::string path = Path::Combine(EmuFolders::Settings, "PCSX2.ini");
	const bool exists = FileSystem::FileExists(path.c_str());
	s_settings = std::make_unique<INISettingsInterface>(path);
	Host::Internal::SetBaseSettingsLayer(s_settings.get());
	const bool loaded = exists && s_settings->Load();
	if (exists && (!loaded || !VMManager::Internal::CheckSettingsVersion()))
	{
		// Never overwrite settings that could not be understood.
		EmitText("error", "PCSX2.ini is damaged or from an incompatible version");
		return false;
	}
	if (!exists)
		VMManager::SetDefaultSettings(*s_settings, true, true, true, true, true);
	for (const auto& [key, value] : overrides)
	{
		const size_t slash = key.rfind('/');
		s_settings->SetStringValue(key.substr(0, slash).c_str(), key.substr(slash + 1).c_str(), value.c_str());
	}
	s_settings->Save();
	VMManager::Internal::LoadStartupSettings();
	return true;
}

static int ListGames(const std::vector<std::string>& dirs)
{
	s_settings->SetStringList("GameList", "RecursivePaths", dirs);
	s_settings->RemoveSection("GameList/Paths");
	GameList::Refresh(false);
	const auto lock = GameList::GetLock();
	for (u32 i = 0; i < GameList::GetEntryCount(); i++)
	{
		const GameList::Entry* e = GameList::GetEntryByIndex(i);
		if (!e->IsDisc())
			continue;
		Emit(fmt::format("{{\"path\":{},\"serial\":{},\"title\":{},\"title_en\":{},\"crc\":\"{:08X}\",\"platform\":\"{}\","
						 "\"region\":{},\"compat\":{},\"size\":{},\"played\":{}}}",
			Json(e->path), Json(e->serial), Json(e->title), Json(e->title_en), e->crc,
			e->type == GameList::EntryType::PS1Disc ? "ps1" : "ps2",
			Json(GameList::RegionToString(e->region, false)), static_cast<int>(e->compatibility_rating), e->total_size,
			static_cast<s64>(e->total_played_time)));
	}
	return 0;
}

// Gives a new controller to the first free player. The keyboard keeps working.
static void MapPad(const std::string& id)
{
	const std::optional<u32> n = StringUtil::FromChars<u32>(id.substr(4));
	if (!id.starts_with("SDL-") || !n || *n > 1)
		return;
	const std::string section = Pad::GetConfigSection(*n);
	std::vector<std::pair<std::string, std::string>> keys;
	for (const auto& [key, value] : s_settings->GetKeyValueList(section.c_str()))
	{
		if (value.starts_with("SDL-"))
			return; // already set up, perhaps by hand
		if (value.starts_with("Keyboard/"))
			keys.emplace_back(key, value);
	}
	const auto mapping = InputManager::GetGenericBindingMapping(id);
	if (mapping.empty())
		return;
	s_settings->SetStringValue(section.c_str(), "Type", "DualShock2");
	Pad::MapController(*s_settings, *n, mapping);
	for (const auto& [key, value] : keys)
		s_settings->AddToStringList(section.c_str(), key.c_str(), value.c_str());
	s_settings->Save();
	VMManager::ApplySettings();
	VMManager::ReloadInputBindings(true);
}

static bool s_park = false;

static void HandleCommand(const std::string& line)
{
	std::istringstream in(line);
	std::string cmd, rest;
	in >> cmd;
	std::getline(in >> std::ws, rest);
	std::istringstream args(rest);

	if (cmd == "key") // key <evdev-independent SDL scancode> <0|1>
	{
		u32 code = 0;
		float value = 0;
		args >> code >> value;
		InputManager::InvokeEvents(InputManager::MakeHostKeyboardKey(code), value);
	}
	else if (cmd == "pause" || cmd == "resume")
		VMManager::SetPaused(cmd == "pause");
	else if (cmd == "reset")
		VMManager::Reset();
	else if (cmd == "park") // saves the exact spot, then ends
	{
		s_park = true;
		VMManager::SetState(VMState::Stopping);
	}
	else if (cmd == "stop")
		VMManager::SetState(VMState::Stopping);
	else if (cmd == "save")
		VMManager::SaveStateToSlot(std::atoi(rest.c_str()), true, [](const std::string& e) { EmitText("error", e); });
	else if (cmd == "load")
	{
		Error error;
		if (!VMManager::LoadStateFromSlot(std::atoi(rest.c_str()), false, &error))
			EmitText("error", error.GetDescription());
	}
	else if (cmd == "disc")
		VMManager::ChangeDisc(CDVD_SourceType::Iso, rest);
	else if (cmd == "apply")
	{
		s_settings->Load();
		VMManager::ApplySettings();
	}
	else if (cmd == "shot")
		MTGS::RunOnGSThread([rest]() { GSQueueSnapshot(rest); });
	else if (cmd == "size")
	{
		u32 w = 0, h = 0;
		if (args >> w >> h && w && h)
		{
			s_width = w;
			s_height = h;
			MTGS::ResizeDisplayWindow(w, h, 1.0f);
		}
	}
}

static int Play(const VMBootParameters& params)
{
	s_cpu_thread = std::this_thread::get_id();
	if (!VMManager::Internal::CPUThreadInitialize())
		return 1;
	VMManager::ApplySettings();

	int result = 0;
	Error error;
	if (VMManager::Initialize(params, &error) == VMBootResult::StartupSuccess)
	{
		VMManager::SetState(VMState::Running);
		std::thread([]() {
			// Plain read(): stdio would hold a lock while waiting, and PCSX2's shutdown flushes all of stdio.
			std::string text;
			char part[512];
			for (ssize_t n; (n = read(STDIN_FILENO, part, sizeof(part))) > 0;)
			{
				text.append(part, static_cast<size_t>(n));
				for (size_t end; (end = text.find('\n')) != std::string::npos; text.erase(0, end + 1))
					Host::RunOnCPUThread([line = text.substr(0, end)]() { HandleCommand(line); });
			}
			// Korogame is gone: save memory cards and leave.
			s_quit = true;
			Host::RunOnCPUThread([]() { VMManager::SetState(VMState::Stopping); });
		}).detach();

		for (bool running = true; running;)
		{
			switch (VMManager::GetState())
			{
				case VMState::Running:
					VMManager::Execute();
					break;
				case VMState::Paused:
				{
					std::unique_lock lock(s_queue_mutex);
					s_queue_cv.wait_for(lock, std::chrono::milliseconds(16), []() { return !s_queue.empty(); });
					lock.unlock();
					DrainQueue();
					VMManager::IdlePollUpdate();
					break;
				}
				case VMState::Resetting:
					VMManager::Reset();
					break;
				case VMState::Stopping:
					VMManager::Shutdown(s_park);
					running = false;
					break;
				default:
					running = false;
					break;
			}
		}
	}
	else
	{
		EmitText("error", error.GetDescription());
		result = 1;
	}
	VMManager::Internal::CPUThreadShutdown();
	EmitEvent("exit");
	return result;
}

int main(int argc, char* argv[])
{
	// stdout belongs to Korogame; the emulator's own log goes to stderr.
	s_out = fdopen(dup(STDOUT_FILENO), "w");
	dup2(STDERR_FILENO, STDOUT_FILENO);

	std::vector<std::pair<std::string, std::string>> overrides;
	std::vector<std::string> dirs;
	VMBootParameters params;
	bool list = false;
	bool window = true;
	for (int i = 1; i < argc; i++)
	{
		const std::string_view a = argv[i];
		const char* next = (i + 1 < argc) ? argv[i + 1] : nullptr;
		if (a == "--version")
		{
			std::fprintf(s_out, "pcsx2-korogame %s\n", GIT_REV);
			return 0;
		}
		else if (a == "--list")
			list = true;
		else if (a == "--headless")
			window = false;
		else if (a == "--data" && next)
			setenv("XDG_CONFIG_HOME", argv[++i], 1);
		else if (a == "--dir" && next)
			dirs.emplace_back(argv[++i]);
		else if (a == "--state" && next)
			params.save_state = argv[++i];
		else if (a == "--fast-boot")
			params.fast_boot = true;
		else if (a == "--size" && next)
		{
			u32 w = 0, h = 0;
			if (std::sscanf(argv[++i], "%ux%u", &w, &h) == 2 && w && h)
			{
				s_width = w;
				s_height = h;
			}
		}
		else if (a == "--set" && next)
		{
			const std::string kv = argv[++i];
			const size_t eq = kv.find('=');
			if (eq == std::string::npos || kv.rfind('/', eq) == std::string::npos)
			{
				std::fprintf(stderr, "--set needs Section/Key=Value\n");
				return 2;
			}
			overrides.emplace_back(kv.substr(0, eq), kv.substr(eq + 1));
		}
		else
			params.filename = a;
	}
	if (!list && params.filename.empty())
	{
		std::fprintf(stderr, "usage: pcsx2-korogame [--data DIR] [--set Section/Key=Value] (--list --dir DIR... | GAME)\n");
		return 2;
	}

	CrashHandler::Install();
	Log::SetConsoleOutputLevel(LOGLEVEL_INFO);
	if (!InitializeConfig(overrides))
		return 1;
	if (list)
		return ListGames(dirs);
	if (window && !ConnectWayland())
	{
		EmitText("error", "no Wayland display");
		return 1;
	}
	int result = 1;
	std::thread([&]() { result = Play(params); }).join();
	std::fflush(nullptr);
	_exit(result); // the stdin reader may still be blocked
}

namespace Host
{
	void CommitBaseSettingChanges() { s_settings->Save(); }
	void LoadSettings(SettingsInterface&, std::unique_lock<std::mutex>&) {}
	void CheckForSettingsChanges(const Pcsx2Config&) {}
	bool RequestResetSettings(bool, bool, bool, bool, bool) { return false; }
	void SetDefaultUISettings(SettingsInterface&) {}
	bool LocaleCircleConfirm() { return false; }
	std::unique_ptr<ProgressCallback> CreateHostProgressCallback() { return ProgressCallback::CreateNullProgressCallback(); }
	void ReportInfoAsync(const std::string_view t, const std::string_view m) { EmitText("info", fmt::format("{}: {}", t, m)); }
	void ReportErrorAsync(const std::string_view t, const std::string_view m) { EmitText("error", fmt::format("{}: {}", t, m)); }
	void OpenURL(const std::string_view) {}
	bool CopyTextToClipboard(const std::string_view) { return false; }
	std::string GetTextFromClipboard() { return {}; }
	void BeginTextInput() {}
	void EndTextInput() {}
	void OnInputDeviceConnected(const std::string_view id, const std::string_view name)
	{
		Emit(fmt::format("{{\"event\":\"pad\",\"id\":{},\"text\":{}}}", Json(id), Json(name)));
		RunOnCPUThread([id = std::string(id)]() { MapPad(id); }, false);
	}
	void OnInputDeviceDisconnected(const InputBindingKey, const std::string_view id) { EmitText("pad-gone", id); }
	void SetMouseMode(bool, bool) {}
	void SetMouseLock(bool) {}

	std::optional<WindowInfo> AcquireRenderWindow(bool)
	{
		WindowInfo wi;
		if (s_surface)
		{
			wi.type = WindowInfo::Type::Wayland;
			wi.display_connection = s_display;
			wi.window_handle = s_surface;
		}
		wi.surface_width = s_width;
		wi.surface_height = s_height;
		wi.surface_refresh_rate = s_refresh;
		return wi;
	}
	std::optional<WindowInfo> GetTopLevelWindowInfo() { return AcquireRenderWindow(false); }
	void ReleaseRenderWindow() {}
	void BeginPresentFrame() {}
	void RequestResizeHostDisplay(s32, s32) {}
	void OnVMStarting() { EmitEvent("starting"); }
	void OnVMStarted() { EmitEvent("started"); }
	void OnVMDestroyed() { EmitEvent("stopped"); }
	void OnVMPaused() { EmitEvent("paused"); }
	void OnVMResumed() { EmitEvent("resumed"); }
	void OnGameChanged(const std::string& title, const std::string&, const std::string&, const std::string& serial, u32 crc, u32)
	{
		Emit(fmt::format("{{\"event\":\"game\",\"text\":{},\"serial\":{},\"crc\":\"{:08X}\"}}", Json(title), Json(serial), crc));
	}
	void OnPerformanceMetricsUpdated()
	{
		Emit(fmt::format("{{\"event\":\"perf\",\"fps\":{:.1f},\"speed\":{:.1f}}}", PerformanceMetrics::GetFPS(), PerformanceMetrics::GetSpeed()));
	}
	void OnSaveStateLoading(const std::string_view) {}
	void OnSaveStateLoaded(const std::string_view f, bool ok) { EmitText(ok ? "loaded" : "load-failed", f); }
	void OnSaveStateSaved(const std::string_view f) { EmitText("saved", f); }

	void RunOnCPUThread(std::function<void()> fn, bool block)
	{
		if (block && std::this_thread::get_id() == s_cpu_thread)
			return fn();
		auto done = std::make_shared<std::atomic_bool>(false);
		{
			std::lock_guard lock(s_queue_mutex);
			s_queue.push_back([fn = std::move(fn), done]() {
				fn();
				*done = true;
				done->notify_all();
			});
		}
		s_queue_cv.notify_one();
		if (block)
			done->wait(false);
	}
	void PumpMessagesOnCPUThread() { DrainQueue(); }

	void RefreshGameListAsync(bool) {}
	void CancelGameListRefresh() {}
	void OnGameListFavoriteChanged(const std::string&) {} // newer releases
	void OnGameSettingsChanged(const std::string&) {} // newer releases
	bool IsFullscreen() { return true; }
	void SetFullscreen(bool) {}
	void OnCaptureStarted(const std::string&) {}
	void OnCaptureStopped() {}
	void RequestExitApplication(bool) { RequestVMShutdown(false, false, false); }
	void RequestExitBigPicture() {}
	void RequestVMShutdown(bool, bool, bool) { VMManager::SetState(VMState::Stopping); }
	void OnAchievementsLoginSuccess(const char*, u32, u32, u32) {}
	void OnAchievementsLoginRequested(Achievements::LoginRequestReason) {}
	void OnAchievementsHardcoreModeChanged(bool) {}
	void OnAchievementsRefreshed() {}
	bool InBatchMode() { return true; }
	bool InNoGUIMode() { return true; }
	bool ShouldPreferHostFileSelector() { return false; }
	void OpenHostFileSelectorAsync(std::string_view, bool, FileSelectorCallback callback, FileSelectorFilters, std::string_view)
	{
		callback(std::string());
	}
	int LocaleSensitiveCompare(std::string_view a, std::string_view b) { return a.compare(b); }

	s32 Internal::GetTranslatedStringImpl(const std::string_view, const std::string_view msg, char* tbuf, size_t space)
	{
		if (msg.size() > space)
			return -1;
		std::copy(msg.begin(), msg.end(), tbuf);
		return static_cast<s32>(msg.size());
	}
	std::string TranslatePluralToString(const char*, const char* msg, const char*, int count)
	{
		std::string r = msg;
		for (size_t p; (p = r.find("%n")) != std::string::npos;)
			r.replace(p, 2, std::to_string(count));
		return r;
	}
} // namespace Host

// Keyboard codes are SDL scancodes. PCSX2 writes key names without spaces.
static std::string KeyName(int code)
{
	std::string n = SDL_GetScancodeName(static_cast<SDL_Scancode>(code));
	std::erase(n, ' ');
	return n;
}
std::optional<u32> InputManager::ConvertHostKeyboardStringToCode(const std::string_view str)
{
	static constexpr std::pair<std::string_view, u32> aliases[] = {{"Shift", SDL_SCANCODE_LSHIFT}, {"Control", SDL_SCANCODE_LCTRL},
		{"Alt", SDL_SCANCODE_LALT}, {"Meta", SDL_SCANCODE_LGUI}, {"Enter", SDL_SCANCODE_KP_ENTER}, {"Period", SDL_SCANCODE_PERIOD},
		{"Comma", SDL_SCANCODE_COMMA}, {"Minus", SDL_SCANCODE_MINUS}, {"Equal", SDL_SCANCODE_EQUALS}, {"Slash", SDL_SCANCODE_SLASH}};
	for (const auto& [name, code] : aliases)
		if (name == str)
			return code;
	for (int i = 1; i < SDL_SCANCODE_COUNT; i++)
		if (KeyName(i) == str)
			return static_cast<u32>(i);
	return std::nullopt;
}
std::optional<std::string> InputManager::ConvertHostKeyboardCodeToString(u32 code)
{
	std::string n = KeyName(static_cast<int>(code));
	return n.empty() ? std::nullopt : std::optional<std::string>(std::move(n));
}
const char* InputManager::ConvertHostKeyboardCodeToIcon(u32) { return nullptr; }

BEGIN_HOTKEY_LIST(g_host_hotkeys)
END_HOTKEY_LIST()
