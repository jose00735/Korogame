// SPDX-License-Identifier: GPL-3.0-or-later
// Korogame frontend for Eden. Based on eden-cli, (c) Eden, yuzu and Citra Emulator Projects.
// LLM-assisted code, local to Korogame: not for submission to Eden.
#include <algorithm>
#include <chrono>
#include <filesystem>
#include <memory>
#include <set>
#include "common/detached_tasks.h"
#include "common/fs/path_util.h"
#include "common/logging.h"
#include "common/param_package.h"
#include "common/scm_rev.h"
#include "common/settings.h"
#include "core/core.h"
#include "core/cpu_manager.h"
#include "core/file_sys/registered_cache.h"
#include "core/file_sys/vfs/vfs_real.h"
#include "core/frontend/emu_window.h"
#include "core/frontend/graphics_context.h"
#include "core/hle/service/am/applet_manager.h"
#include "core/hle/service/filesystem/filesystem.h"
#include "core/loader/loader.h"
#include "core/perf_stats.h"
#include "frontend_common/content_manager.h"
#include "frontend_common/firmware_manager.h"
#include "hid_core/hid_core.h"
#include "input_common/drivers/keyboard.h"
#include "input_common/main.h"
#include "sdl_config.h"
#include "video_core/gpu.h"
#include "video_core/rasterizer_interface.h"
#include "video_core/renderer_base.h"
#include "korogame.h"

namespace {
class Context : public Core::Frontend::GraphicsContext {};

/// The surface that Korogame shows.
class Surface final : public Core::Frontend::EmuWindow {
public:
    explicit Surface(InputCommon::InputSubsystem& input) : m_input{input} {
        m_input.Initialize();
        window_info.type = Core::Frontend::WindowSystemType::Wayland;
        window_info.display_connection = korogame::display;
        window_info.render_surface = korogame::surface;
        Resize();
    }
    ~Surface() override {
        m_input.Shutdown();
    }
    void Resize() {
        const std::pair<u32, u32> size{korogame::width, korogame::height};
        NotifyClientAreaSizeChanged(size);
        UpdateCurrentFramebufferLayout(size.first, size.second);
    }
    std::unique_ptr<Core::Frontend::GraphicsContext> CreateSharedContext() const override {
        return std::make_unique<Context>();
    }
    bool IsShown() const override {
        return true;
    }

private:
    InputCommon::InputSubsystem& m_input;
};

/// Player 1 of Korogame is player 1 here. Without any controller, the keyboard plays.
class Players {
public:
    Players(Core::System& system, InputCommon::InputSubsystem& input) : m_system{system}, m_input{input} {}
    /// Whether something changed.
    bool Look() {
        std::vector<Common::ParamPackage> pads;
        for (const auto& d : m_input.GetInputDevices()) {
            // All of Korogame's virtual controllers are of one kind: their number is the player's.
            if (d.Get("engine", "") == "sdl" && !d.Has("guid2")) {
                pads.push_back(d);
            }
        }
        if (pads.size() == m_count) {
            return false;
        }
        m_count = pads.size();
        std::ranges::stable_sort(pads, {}, [](const auto& d) { return d.Get("port", 0); });
        auto& players = Settings::values.players.GetValue();
        for (std::size_t i = 0; i < std::min<std::size_t>(pads.size(), 8); ++i) {
            for (const auto& [button, param] : m_input.GetButtonMappingForDevice(pads[i])) {
                players[i].buttons[button] = param.Serialize();
            }
            for (const auto& [stick, param] : m_input.GetAnalogMappingForDevice(pads[i])) {
                players[i].analogs[stick] = param.Serialize();
            }
            for (const auto& [motion, param] : m_input.GetMotionMappingForDevice(pads[i])) {
                players[i].motions[motion] = param.Serialize();
            }
            players[i].connected = true;
            players[i].controller_type = Settings::ControllerType::ProController;
            korogame::Emit("{\"event\":\"pad\",\"id\":\"" + std::to_string(i) + "\",\"text\":" + korogame::Json(pads[i].Get("display", "")) + "}");
        }
        players[0].connected = true;
        if (m_ready) {
            m_system.HIDCore().ReloadInputDevices();
        }
        return true;
    }
    void Ready() {
        m_ready = true;
    }

private:
    Core::System& m_system;
    InputCommon::InputSubsystem& m_input;
    std::size_t m_count = 0;
    bool m_ready = false;
};

bool IsGame(const std::filesystem::path& p) {
    std::string e = p.extension().string();
    std::ranges::transform(e, e.begin(), [](unsigned char c) { return std::tolower(c); });
    return e == ".xci" || e == ".nsp" || e == ".nro" || e == ".nca";
}

int List(Core::System& system, const std::vector<std::string>& dirs) {
    std::set<std::string> seen;
    for (const auto& dir : dirs) {
        std::error_code ec;
        const auto options = std::filesystem::directory_options::skip_permission_denied;
        for (std::filesystem::recursive_directory_iterator it{dir, options, ec}, end; it != end; it.increment(ec)) {
            if (ec) {
                break;
            }
            if (!it->is_regular_file(ec) || !IsGame(it->path())) {
                continue;
            }
            const auto file = system.GetFilesystem()->OpenFile(it->path().string(), FileSys::OpenMode::Read);
            const auto loader = file ? Loader::GetLoader(system, file) : nullptr;
            u64 id = 0;
            std::string title;
            if (!loader) {
                continue;
            }
            const bool known = loader->ReadProgramId(id) == Loader::ResultStatus::Success && id != 0;
            if (known && (id & 0xFFF) != 0) {
                continue; // an update or DLC
            }
            if (loader->ReadTitle(title) != Loader::ResultStatus::Success) {
                title.clear();
            }
            const std::string serial = known ? fmt::format("{:016X}", id) : std::string{};
            if (known && !seen.insert(serial).second) {
                continue;
            }
            korogame::Game(it->path().string(), serial, title, "switch");
        }
    }
    return 0;
}

int Install(Core::System& system, const std::string& path) {
    std::filesystem::path p{path};
    const auto progress = [](std::size_t, std::size_t) { return false; };
    const auto result = ContentManager::InstallNSP(system, *system.GetFilesystem(), path, progress);
    switch (result) {
    case ContentManager::InstallResult::Success:
    case ContentManager::InstallResult::Overwrite:
        korogame::Text("info", "Installed " + p.filename().string());
        return 0;
    case ContentManager::InstallResult::BaseInstallAttempted:
        korogame::Text("error", "This is a whole game, not an update or DLC: add its folder instead");
        return 1;
    default:
        korogame::Text("error", "This file could not be installed. Eden needs the keys of your console (prod.keys) to read it");
        return 1;
    }
}

std::string Explain(Core::SystemResultStatus status) {
    using enum Core::SystemResultStatus;
    if (static_cast<u32>(status) > static_cast<u32>(ErrorLoader)) {
        const auto code = static_cast<Loader::ResultStatus>(static_cast<u32>(status) - static_cast<u32>(ErrorLoader));
        std::string text = Loader::GetResultStatusString(code);
        if (text.find("ey") != std::string::npos && !ContentManager::AreKeysPresent()) {
            return "the keys of your console are missing. Import them: Nintendo Switch > Import files";
        }
        return text;
    }
    switch (status) {
    case ErrorGetLoader:
        return "Eden does not know this kind of file";
    case ErrorVideoCore:
        return "the graphics could not be started. Eden needs a recent Vulkan driver";
    default:
        return "the game could not be loaded";
    }
}
} // namespace

// SetAppDirectory does nothing on Linux: every folder has to be named, or Eden uses the home folder.
static void UseFolder(const std::filesystem::path& data) {
    using enum Common::FS::EdenPath;
    const std::pair<Common::FS::EdenPath, const char*> all[] = {
        {EdenDir, ""}, {AmiiboDir, "amiibo"}, {CacheDir, "cache"}, {ConfigDir, "config"}, {CrashDumpsDir, "crash_dumps"},
        {DumpDir, "dump"}, {KeysDir, "keys"}, {LoadDir, "load"}, {LogDir, "log"}, {NANDDir, "nand"}, {PlayTimeDir, "play_time"},
        {SaveDir, "nand"}, {ScreenshotsDir, "screenshots"}, {SDMCDir, "sdmc"}, {ShaderDir, "shader"}, {TASDir, "tas"}, {IconsDir, "icons"}};
    for (const auto& [which, name] : all) {
        const auto path = *name ? data / name : data;
        std::filesystem::create_directories(path);
        Common::FS::SetEdenPath(which, path);
    }
}

int main(int argc, char** argv) {
    korogame::TakeOutput();
    korogame::Options o;
    if (!korogame::Parse(argc, argv, o)) {
        std::fprintf(stderr, "usage: eden-korogame --data DIR (--list --dir DIR... | --install FILE | GAME)\n");
        return 2;
    }
    if (o.version) {
        std::fprintf(korogame::out, "eden-korogame %s\n", Common::g_scm_desc);
        return 0;
    }
    std::filesystem::create_directories(std::filesystem::path{o.data} / "config");
    UseFolder(o.data);
    Common::Log::Initialize();
    Common::Log::SetColorConsoleBackendEnabled(true);
    Common::Log::Start();
    Common::DetachedTasks detached_tasks;

    const auto file = std::filesystem::path{o.data} / "config" / "config.ini";
    const bool first = !std::filesystem::exists(file);
    SdlConfig config{file.string()};
    UseFolder(o.data); // the settings may name folders of another place
    if (first) {
        Settings::values.renderer_backend.SetValue(Settings::RendererBackend::Vulkan);
    }

    Core::System system{};
    system.Initialize();
    InputCommon::InputSubsystem input{};
    system.ApplySettings();
    system.SetContentProvider(std::make_unique<FileSys::ContentProviderUnion>());
    system.SetFilesystem(std::make_shared<FileSys::RealVfsFilesystem>());
    system.GetFileSystemController().CreateFactories(*system.GetFilesystem());
    system.GetUserChannel().clear();
    if (o.list || !o.install.empty()) {
        const int result = o.list ? List(system, o.dirs) : Install(system, o.install);
        std::fflush(nullptr);
        _exit(result);
    }
    if (!korogame::ConnectWayland()) {
        korogame::Text("error", "no Wayland display");
        return 1;
    }

    auto window = std::make_unique<Surface>(input);
    Players players{system, input};
    // Controllers show up a moment after the start.
    for (int i = 0; i < 20 && !players.Look(); ++i) {
        input.PumpEvents();
        std::this_thread::sleep_for(std::chrono::milliseconds(25));
    }
    Service::AM::FrontendAppletParameters parameters{.applet_id = Service::AM::AppletId::Application};
    korogame::Event("starting");
    const auto loaded = system.Load(*window, o.game, parameters);
    if (loaded != Core::SystemResultStatus::Success) {
        korogame::Text("error", Explain(loaded));
        korogame::Event("exit");
        std::fflush(nullptr);
        _exit(1);
    }
    if (FirmwareManager::GameRequiresFirmware(system.GetApplicationProcessProgramID()) && !FirmwareManager::CheckFirmwarePresence(system)) {
        korogame::Text("info", "This game needs the console's firmware. Import it: Nintendo Switch > Import files");
    }

    system.GPU().Start();
    system.GetCpuManager().OnGpuReady();
    if (Settings::values.use_disk_shader_cache.GetValue()) {
        system.Renderer().ReadRasterizer()->LoadDiskResources(system.GetApplicationProcessProgramID(), std::stop_token{}, [](VideoCore::LoadCallbackStage stage, std::size_t done, std::size_t total) {
            if (total > 0 && stage == VideoCore::LoadCallbackStage::Build) {
                korogame::Progress("Compiling shaders", done, total);
            }
        });
    }
    players.Ready();

    korogame::Queue queue;
    bool open = true;
    bool paused = false;
    system.RegisterExitCallback([&] { queue.Push([&] { open = false; }); });
    korogame::ReadCommands(
        [&](korogame::Command c) {
            queue.Push([&, c] {
                if (c.name == "key") {
                    const auto [code, down] = c.Pair();
                    down ? input.GetKeyboard()->PressKey(code) : input.GetKeyboard()->ReleaseKey(code);
                } else if (c.name == "pause" && !paused) {
                    system.Pause();
                    paused = true;
                } else if (c.name == "resume" && paused) {
                    system.Run();
                    paused = false;
                } else if (c.name == "stop" || c.name == "park") {
                    open = false;
                } else if (c.name == "size") {
                    window->Resize();
                } else if (c.name == "save" || c.name == "load" || c.name == "reset") {
                    korogame::Text("info", "Eden cannot do that: use the game's own menu");
                }
            });
        },
        [&] { queue.Push([&] { open = false; }); });

    system.Run();
    korogame::Event("started");
    auto last = std::chrono::steady_clock::now();
    while (open) {
        queue.Wait(4); // the controllers are read here, several times for each picture
        queue.Run();
        input.PumpEvents();
        if (const auto now = std::chrono::steady_clock::now(); now - last > std::chrono::seconds(1)) {
            last = now;
            players.Look();
            if (!paused) {
                const auto p = system.GetAndResetPerfStats();
                korogame::Perf(p.average_game_fps, p.emulation_speed * 100.0);
            }
        }
    }
    system.DetachDebugger();
    if (paused) {
        // While it is paused the sound that was calculated ahead piles up, and closing waits for it to be played.
        system.Run();
        std::this_thread::sleep_for(std::chrono::milliseconds(150));
    }
    system.ShutdownMainProcess();
    detached_tasks.WaitForAllTasks();
    korogame::Event("exit");
    std::fflush(nullptr);
    _exit(0); // the stdin reader may still be blocked
}

#define VMA_IMPLEMENTATION
#include "video_core/vulkan_common/vma.h"
