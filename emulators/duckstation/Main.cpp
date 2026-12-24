// SPDX-License-Identifier: GPL-3.0-or-later
// Korogame frontend for DuckStation. Based on duckstation-regtest, (c) Connor McLaughlin, from the last
// version of DuckStation under the GPL. LLM-assisted code, local to Korogame: not for submission to DuckStation.
#include "core/achievements.h"
#include "core/controller.h"
#include "core/fullscreen_ui.h"
#include "core/game_list.h"
#include "core/gpu.h"
#include "core/host.h"
#include "core/system.h"
#include "scmversion/scmversion.h"
#include "util/gpu_device.h"
#include "util/imgui_fullscreen.h"
#include "util/imgui_manager.h"
#include "util/ini_settings_interface.h"
#include "util/input_manager.h"
#include "util/platform_misc.h"
#include "common/crash_handler.h"
#include "common/error.h"
#include "common/file_system.h"
#include "common/log.h"
#include "common/path.h"
#include "common/progress_callback.h"
#include "common/string_util.h"
#include "korogame.h"
#include <SDL_keyboard.h>

static std::unique_ptr<INISettingsInterface> s_settings;
static korogame::Queue s_queue;
static std::thread::id s_cpu_thread;

static bool InitializeConfig(const korogame::Options& o)
{
	EmuFolders::AppRoot = Path::Canonicalize(Path::GetDirectory(FileSystem::GetProgramPath()));
	EmuFolders::Resources = Path::Combine(EmuFolders::AppRoot, "resources");
	EmuFolders::DataRoot = o.data;
	FileSystem::EnsureDirectoryExists(o.data.c_str(), true);
	if (!FileSystem::DirectoryExists(EmuFolders::Resources.c_str()))
	{
		korogame::Text("error", "DuckStation's resources folder is missing");
		return false;
	}
	const std::string path = Path::Combine(EmuFolders::DataRoot, "settings.ini");
	const bool exists = FileSystem::FileExists(path.c_str());
	s_settings = std::make_unique<INISettingsInterface>(path);
	Host::Internal::SetBaseSettingsLayer(s_settings.get());
	if (exists && !s_settings->Load())
	{
		// Never overwrite settings that could not be understood.
		korogame::Text("error", "DuckStation's settings.ini is damaged");
		return false;
	}
	if (!exists)
	{
		System::SetDefaultSettings(*s_settings);
		EmuFolders::SetDefaults();
		EmuFolders::Save(*s_settings);
		InputManager::SetDefaultSourceConfig(*s_settings);
		s_settings->SetBoolValue("Main", "ConfirmPowerOff", false);
		s_settings->SetStringValue("Pad1", "Type", "AnalogController");
		static constexpr std::pair<const char*, const char*> keys[] = {{"Up", "Up"}, {"Right", "Right"}, {"Down", "Down"}, {"Left", "Left"}, {"Triangle", "I"}, {"Circle", "L"},
			{"Cross", "K"}, {"Square", "J"}, {"Select", "Backspace"}, {"Start", "Return"}, {"L1", "Q"}, {"R1", "E"}, {"L2", "1"}, {"R2", "3"}};
		for (const auto& [button, key] : keys)
			s_settings->SetStringValue("Pad1", button, (std::string("Keyboard/") + key).c_str());
	}
	for (const auto& [key, value] : o.set)
	{
		const auto [section, name] = korogame::Split(key);
		s_settings->SetStringValue(section.c_str(), name.c_str(), value.c_str());
	}
	s_settings->Save();
	EmuFolders::LoadConfig(*s_settings);
	EmuFolders::EnsureFoldersExist();
	ImGuiManager::SetFontPathAndRange(std::string(), {0x0020, 0x00FF, 0, 0});
	return true;
}

static int ListGames(const std::vector<std::string>& dirs)
{
	s_settings->SetStringList("GameList", "RecursivePaths", dirs);
	s_settings->DeleteValue("GameList", "Paths");
	GameList::Refresh(false, false, ProgressCallback::NullProgressCallback);
	const auto lock = GameList::GetLock();
	for (u32 i = 0; i < GameList::GetEntryCount(); i++)
	{
		const GameList::Entry& e = *GameList::GetEntryByIndex(i);
		if (!e.IsDisc() || (e.disc_set_member && e.disc_set_index > 0))
			continue; // the other discs are reached from the first one
		korogame::Game(e.path, e.serial, e.disc_set_member ? e.disc_set_name : e.title, "ps1");
	}
	return 0;
}

// Gives a new controller to its player. The keyboard keeps working.
static void MapPad(const std::string& id)
{
	const std::optional<u32> n = id.starts_with("SDL-") ? StringUtil::FromChars<u32>(id.substr(4)) : std::nullopt;
	if (!n || *n > 1)
		return;
	const std::string section = Controller::GetSettingsSection(*n);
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
	s_settings->SetStringValue(section.c_str(), "Type", "AnalogController");
	InputManager::MapController(*s_settings, *n, mapping);
	for (const auto& [key, value] : keys)
		s_settings->AddToStringList(section.c_str(), key.c_str(), value.c_str());
	s_settings->Save();
	System::ApplySettings(false);
	System::ReloadInputBindings();
}

static void HandleCommand(const korogame::Command& c)
{
	const auto slot = [&]() { return System::GetGameSaveStateFileName(System::GetGameSerial(), c.Number(1)); };
	Error error;
	if (c.name == "key")
	{
		const auto [code, down] = c.Pair();
		InputManager::InvokeEvents(InputManager::MakeHostKeyboardKey(code), static_cast<float>(down));
	}
	else if (c.name == "pause" || c.name == "resume")
		System::PauseSystem(c.name == "pause");
	else if (c.name == "reset")
		System::ResetSystem();
	else if (c.name == "stop" || c.name == "park") // park saves the exact spot first
		System::ShutdownSystem(c.name == "park");
	else if (c.name == "save" && !System::SaveState(slot().c_str(), &error, false))
		korogame::Text("error", error.GetDescription());
	else if (c.name == "load" && !System::LoadState(slot().c_str(), &error, true))
		korogame::Text("error", error.GetDescription());
	else if (c.name == "size" && g_gpu_device)
		Host::ResizeDisplayWindow(korogame::width, korogame::height, 1.0f);
}

static int Play(const korogame::Options& o)
{
	s_cpu_thread = std::this_thread::get_id();
	Error error;
	if (!System::Internal::ProcessStartup(&error) || !System::Internal::CPUThreadInitialize(&error))
	{
		korogame::Text("error", error.GetDescription());
		return 1;
	}
	System::LoadSettings(false);
	System::ReloadInputSources();

	int result = 0;
	SystemBootParameters params(o.game);
	params.save_state = o.state;
	if (System::BootSystem(std::move(params), &error))
	{
		korogame::ReadCommands([](korogame::Command c) { s_queue.Push([c]() { HandleCommand(c); }); },
			[]() { s_queue.Push([]() { System::ShutdownSystem(false); }); }); // memory cards are saved on the way out
		while (System::IsValid())
		{
			if (System::IsRunning())
				System::Execute();
			else
			{
				s_queue.Wait(16);
				s_queue.Run();
				if (System::IsValid())
					System::Internal::IdlePollUpdate();
			}
		}
	}
	else
	{
		korogame::Text("error", error.GetDescription());
		result = 1;
	}
	Host::ReleaseGPUDevice();
	System::Internal::CPUThreadShutdown();
	System::Internal::ProcessShutdown();
	korogame::Event("exit");
	return result;
}

int main(int argc, char* argv[])
{
	korogame::TakeOutput();
	korogame::Options o;
	if (!korogame::Parse(argc, argv, o))
	{
		std::fprintf(stderr, "usage: duckstation-korogame --data DIR [--set Section/Key=Value] (--list --dir DIR... | GAME)\n");
		return 2;
	}
	if (o.version)
	{
		std::fprintf(korogame::out, "duckstation-korogame %s\n", g_scm_tag_str);
		return 0;
	}
	CrashHandler::Install([]() {});
	Log::SetConsoleOutputParams(true);
	Error error;
	if (!System::Internal::PerformEarlyHardwareChecks(&error))
	{
		korogame::Text("error", error.GetDescription());
		return 1;
	}
	if (!InitializeConfig(o))
		return 1;
	if (o.list)
		return ListGames(o.dirs);
	if (!korogame::ConnectWayland())
	{
		korogame::Text("error", "no Wayland display");
		return 1;
	}
	int result = 1;
	std::thread([&]() { result = Play(o); }).join();
	std::fflush(nullptr);
	_exit(result); // the stdin reader may still be blocked
}

static std::string Joined(std::string_view title, std::string_view message)
{
	return title.empty() ? std::string(message) : std::string(title) + ": " + std::string(message);
}
void Host::ReportFatalError(std::string_view title, std::string_view message)
{
	korogame::Text("error", Joined(title, message));
	_exit(1);
}
void Host::ReportErrorAsync(std::string_view title, std::string_view message) { korogame::Text("error", Joined(title, message)); }
bool Host::ConfirmMessage(std::string_view title, std::string_view message)
{
	korogame::Text("info", Joined(title, message));
	return true;
}
void Host::ReportDebuggerMessage(std::string_view) {}
std::span<const std::pair<const char*, const char*>> Host::GetAvailableLanguageList() { return {}; }
bool Host::ChangeLanguage(const char*) { return false; }
s32 Host::Internal::GetTranslatedStringImpl(std::string_view, std::string_view msg, char* tbuf, size_t space)
{
	if (msg.size() > space)
		return -1;
	std::copy(msg.begin(), msg.end(), tbuf);
	return static_cast<s32>(msg.size());
}
std::string Host::TranslatePluralToString(const char*, const char* msg, const char*, int count)
{
	std::string r = msg;
	for (size_t p; (p = r.find("%n")) != std::string::npos;)
		r.replace(p, 2, std::to_string(count));
	return r;
}
SmallString Host::TranslatePluralToSmallString(const char* context, const char* msg, const char* d, int count)
{
	return SmallString(std::string_view(TranslatePluralToString(context, msg, d, count)));
}
void Host::LoadSettings(SettingsInterface&, std::unique_lock<std::mutex>&) {}
void Host::CheckForSettingsChanges(const Settings&) {}
void Host::CommitBaseSettingChanges() { s_settings->Save(); }
bool Host::ResourceFileExists(std::string_view f, bool) { return FileSystem::FileExists(Path::Combine(EmuFolders::Resources, f).c_str()); }
std::optional<DynamicHeapArray<u8>> Host::ReadResourceFile(std::string_view f, bool) { return FileSystem::ReadBinaryFile(Path::Combine(EmuFolders::Resources, f).c_str()); }
std::optional<std::string> Host::ReadResourceFileToString(std::string_view f, bool) { return FileSystem::ReadFileToString(Path::Combine(EmuFolders::Resources, f).c_str()); }
std::optional<std::time_t> Host::GetResourceFileTimestamp(std::string_view f, bool)
{
	FILESYSTEM_STAT_DATA sd;
	if (!FileSystem::StatFile(Path::Combine(EmuFolders::Resources, f).c_str(), &sd))
		return std::nullopt;
	return sd.ModificationTime;
}
void Host::OnSystemStarting() { korogame::Event("starting"); }
void Host::OnSystemStarted() { korogame::Event("started"); }
void Host::OnSystemDestroyed() { korogame::Event("stopped"); }
void Host::OnSystemPaused() { korogame::Event("paused"); }
void Host::OnSystemResumed() { korogame::Event("resumed"); }
void Host::OnIdleStateChanged() {}
void Host::OnPerformanceCountersUpdated() { korogame::Perf(System::GetFPS(), System::GetEmulationSpeed()); }
void Host::OnGameChanged(const std::string&, const std::string& serial, const std::string& name)
{
	korogame::Emit("{\"event\":\"game\",\"text\":" + korogame::Json(name) + ",\"serial\":" + korogame::Json(serial) + "}");
}
void Host::OnMediaCaptureStarted() {}
void Host::OnMediaCaptureStopped() {}
void Host::PumpMessagesOnCPUThread() { s_queue.Run(); }
void Host::RunOnCPUThread(std::function<void()> fn, bool block)
{
	if (block && std::this_thread::get_id() == s_cpu_thread)
		fn();
	else if (block)
		s_queue.PushAndWait(std::move(fn));
	else
		s_queue.Push(std::move(fn));
}
void Host::RequestResizeHostDisplay(s32, s32) {}
void Host::RequestExitApplication(bool) { RequestSystemShutdown(false, false); }
void Host::RequestExitBigPicture() {}
void Host::RequestSystemShutdown(bool, bool save) { RunOnCPUThread([save]() { System::ShutdownSystem(save); }); }
bool Host::IsFullscreen() { return true; }
void Host::SetFullscreen(bool) {}
std::optional<WindowInfo> Host::AcquireRenderWindow(bool)
{
	WindowInfo wi;
	wi.type = WindowInfo::Type::Wayland;
	wi.display_connection = korogame::display;
	wi.window_handle = korogame::surface;
	wi.surface_width = korogame::width;
	wi.surface_height = korogame::height;
	wi.surface_refresh_rate = 60.0f;
	return wi;
}
void Host::ReleaseRenderWindow() {}
void Host::FrameDone() {}
void Host::OpenURL(std::string_view) {}
bool Host::CopyTextToClipboard(std::string_view) { return false; }
void Host::SetMouseMode(bool, bool) {}
void Host::OnAchievementsLoginRequested(Achievements::LoginRequestReason) {}
void Host::OnAchievementsLoginSuccess(const char*, u32, u32, u32) {}
void Host::OnAchievementsRefreshed() {}
void Host::OnAchievementsHardcoreModeChanged(bool) {}
void Host::OnCoverDownloaderOpenRequested() {}
bool Host::ShouldPreferHostFileSelector() { return false; }
void Host::OpenHostFileSelectorAsync(std::string_view, bool, FileSelectorCallback callback, FileSelectorFilters, std::string_view) { callback(std::string()); }
void Host::AddFixedInputBindings(SettingsInterface&) {}
void Host::OnInputDeviceConnected(std::string_view id, std::string_view name)
{
	korogame::Emit("{\"event\":\"pad\",\"id\":" + korogame::Json(id) + ",\"text\":" + korogame::Json(name) + "}");
	RunOnCPUThread([id = std::string(id)]() { MapPad(id); });
}
void Host::OnInputDeviceDisconnected(InputBindingKey, std::string_view id) { korogame::Text("pad-gone", id); }
std::optional<WindowInfo> Host::GetTopLevelWindowInfo() { return AcquireRenderWindow(false); }
void Host::RefreshGameListAsync(bool) {}
void Host::CancelGameListRefresh() {}

// Keyboard codes are SDL scancodes. DuckStation writes key names without spaces.
static std::string KeyName(int code)
{
	std::string n = SDL_GetScancodeName(static_cast<SDL_Scancode>(code));
	std::erase(n, ' ');
	return n;
}
std::optional<u32> InputManager::ConvertHostKeyboardStringToCode(std::string_view str)
{
	for (int i = 1; i < SDL_NUM_SCANCODES; i++)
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
