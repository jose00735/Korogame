// SPDX-License-Identifier: GPL-2.0-only
// Korogame frontend for RPCS3. Based on its headless application, (c) RPCS3 contributors.
// LLM-assisted code, local to Korogame: not for submission to RPCS3.
#include "stdafx.h"
#include "main_application.h"
#include "rpcs3_version.h"
#include "rpcs3qt/localized_emu.h"
#include "rpcs3qt/main_window.h"
#include "Emu/emu_callbacks.h"
#include "Emu/System.h"
#include "Emu/system_config.h"
#include "Emu/system_progress.hpp"
#include "Emu/system_utils.hpp"
#include "Emu/Cell/Modules/cellOskDialog.h"
#include "Emu/Io/Null/null_camera_handler.h"
#include "Emu/Io/Null/null_music_handler.h"
#include "Emu/Io/pad_config.h"
#include "Emu/RSX/Core/RSXRendererFactory.h"
#include "Emu/RSX/GSFrameBase.h"
#include "Emu/Io/PadHandler.h"
#include "Input/pad_thread.h"
#include "Utilities/Thread.h"
#include "util/sysinfo.hpp"
#include "util/video_source.h"
#include "korogame.h"

#include <QCoreApplication>
#include <QThread>
#include <QTimer>
#include <clocale>
#include <thread>
#include <sys/prctl.h>
#include <sys/resource.h>

LOG_CHANNEL(sys_log, "SYS");
extern atomic_t<bool> g_headless;

namespace
{
	/// The surface that Korogame shows.
	class Frame final : public GSFrameBase
	{
	public:
		void close() override {}
		void reset() override {}
		video_renderer renderer() const override { return video_renderer::vulkan; }
		bool shown() override { return true; }
		void hide() override {}
		void show() override {}
		void toggle_fullscreen() override {}
		void delete_context(draw_context_t) override {}
		draw_context_t make_context() override { return nullptr; }
		void set_current(draw_context_t) override {}
		void flip(draw_context_t, bool) override {}
		int client_width() override { return static_cast<int>(korogame::width.load()); }
		int client_height() override { return static_cast<int>(korogame::height.load()); }
		f64 client_display_rate() override { return 60.; }
		bool has_alpha() override { return false; }
		display_handle_t handle() const override { return std::make_pair(korogame::display, korogame::surface); }
		bool can_consume_frame() const override { return false; }
		void present_frame(std::vector<u8>&&, u32, u32, u32, bool) const override {}
		void take_screenshot(std::vector<u8>&&, u32, u32, bool) override {}
		void update_title(double fps) override { korogame::Perf(fps, 0.); }
	};

	void InMainThread(std::function<void()> fn)
	{
		QMetaObject::invokeMethod(qApp, std::move(fn), Qt::QueuedConnection);
	}
	std::atomic_bool s_quitting = false;
	bool s_again = false; // the game starts again when it has ended
	std::string s_game;
	bool s_failed = false;
	// RPCS3 compiles the game's program before its first start, which can take minutes.
	void WatchProgress()
	{
		std::thread([]()
		{
			u32 was = umax;
			while (!s_quitting)
			{
				std::this_thread::sleep_for(std::chrono::milliseconds(200));
				if (!g_progr_text)
					continue;
				const bool parts = g_progr_ptotal != 0;
				const u32 total = parts ? +g_progr_ptotal : +g_progr_ftotal, done = parts ? +g_progr_pdone : +g_progr_fdone;
				if (total && done != was)
					korogame::Progress(static_cast<std::string>(g_progr_text), was = done, total);
			}
		}).detach();
	}
	void Leave()
	{
		if (!s_quitting.exchange(true))
			InMainThread([]() { QCoreApplication::quit(); });
	}

	void Boot()
	{
		Emu.SetForceBoot(true);
		if (const game_boot_result r = Emu.BootGame(s_game); r != game_boot_result::no_errors)
		{
			korogame::Text("error", r == game_boot_result::firmware_missing ? "the PlayStation 3 firmware is missing. Import it: PlayStation 3 > Import files" : fmt::format("RPCS3 cannot start this game: %s", r));
			s_failed = true;
			Leave();
		}
	}

	// Moving covers and music of RPCS3's own menus: Korogame has its own ones.
	class NoVideo final : public video_source
	{
		void set_iso_path(const std::string&) override {}
		void set_video_path(const std::string&, bool) override {}
		void set_audio_path(const std::string&, bool) override {}
		void set_active(bool) override {}
		bool get_active() const override { return false; }
		bool has_new() const override { return false; }
		void get_image(std::vector<u8>&, int&, int&, int&, int&) override {}
	};

	class Application final : public QCoreApplication, public main_application
	{
	public:
		Application(int& argc, char** argv) : QCoreApplication(argc, argv) {}
		void Init() override
		{
			create_callbacks();
			InitializeEmulator("00000001", false, false);
			std::setlocale(LC_NUMERIC, "C");
		}

	private:
		QThread* get_thread() override { return thread(); }
		void create_callbacks() override
		{
			main_application::create_callbacks();
			auto& c = g_emu_callbacks;
			c.call_from_main_thread = [](std::function<void()> fn, atomic_t<u32>* wake_up)
			{
				auto run = [fn = std::move(fn), wake_up]()
				{
					fn();
					if (wake_up)
					{
						*wake_up = true;
						wake_up->notify_one();
					}
				};
				// The main thread would wait for itself.
				if (QThread::currentThread() == qApp->thread())
					run();
				else
					InMainThread(std::move(run));
			};
			c.try_to_quit = [](bool force, std::function<void()> on_exit)
			{
				if (force && on_exit)
					on_exit();
				Leave();
				return true;
			};
			c.init_gs_render = [](utils::serial* ar) { rsx::create_render_thread(ar); };
			c.get_gs_frame = []() -> std::unique_ptr<GSFrameBase> { return std::make_unique<Frame>(); };
			c.replace_gs_frame = c.get_gs_frame;
			c.close_gs_frame = []() {};
			c.get_camera_handler = []() -> std::shared_ptr<camera_handler_base> { return std::make_shared<null_camera_handler>(); };
			c.get_music_handler = []() -> std::shared_ptr<music_handler_base> { return std::make_shared<null_music_handler>(); };
			c.get_osk_dialog = []() -> std::shared_ptr<OskDialogBase> { return {}; }; // RPCS3 draws its own one into the picture
			c.on_run = [](bool) { korogame::Event("started"); };
			c.on_pause = []() { korogame::Event("paused"); };
			c.on_resume = []() { korogame::Event("resumed"); };
			c.on_stop = []()
			{
				if (!std::exchange(s_again, false))
				{
					korogame::Event("stopped");
					return Leave();
				}
				InMainThread([]() { Boot(); }); // after the rest of the end
			};
			c.on_ready = []() {};
			c.on_emulation_stop_no_response = [](std::shared_ptr<atomic_t<bool>> closed, int)
			{
				if (!closed || !*closed)
				{
					korogame::Text("error", "RPCS3 did not stop by itself");
					_exit(1);
				}
			};
			c.on_save_state_progress = [](std::shared_ptr<atomic_t<bool>>, stx::shared_ptr<utils::serial>, stx::atomic_ptr<std::string>*, std::shared_ptr<void>) {};
			c.enable_disc_eject = [](bool) {};
			c.enable_disc_insert = [](bool) {};
			c.on_missing_fw = []() { korogame::Text("error", "the PlayStation 3 firmware is missing. Import it: PlayStation 3 > Import files"); };
			c.handle_taskbar_progress = [](s32, s32) {};
			c.get_localized_string = [](localized_string_id id, const char* args) { return localized_emu::get_string(id, args); };
			c.get_localized_u32string = [](localized_string_id id, const char* args) { return localized_emu::get_u32string(id, args); };
			c.get_localized_setting = [](const cfg::_base*, u32) { return std::string{}; };
			c.play_sound = [](const std::string&, std::optional<f32>) {};
			c.add_breakpoint = [](u32) {};
			c.display_sleep_control_supported = []() { return false; };
			c.enable_display_sleep = [](bool) {};
			c.check_microphone_permissions = []() {};
			c.make_video_source = []() { return std::make_unique<NoVideo>(); };
		}
	};

	/// Player 1 of Korogame is player 1 here. All of its virtual controllers have the same name, and a number
	/// at its end: so the places can be given before a controller is switched on.
	void MapPads()
	{
		auto handler = pad_thread::GetHandler(pad_handler::sdl);
		if (!handler || !handler->Init())
			return;
		std::string name = "Xbox 360 Controller";
		for (const auto& d : handler->list_devices())
			if (const auto end = d.name.rfind(' '); end != std::string::npos && d.name.ends_with(" 1"))
			{
				name = d.name.substr(0, end);
				break;
			}
		g_cfg_input.from_default();
		for (int i = 0; i < 4; i++)
		{
			auto& player = *g_cfg_input.player[i];
			player.handler.set(pad_handler::sdl);
			player.device.from_string(fmt::format("%s %d", name, i + 1));
			player.config.from_default();
			pad_thread::InitPadConfig(player.config, pad_handler::sdl, handler);
			player.config.ps.from_string(""); // the Xbox button belongs to Korogame
		}
		g_cfg_input.save("", "Default");
		korogame::Emit("{\"event\":\"pad\",\"id\":\"0\",\"text\":" + korogame::Json(name) + "}");
	}

	int Install(const std::string& file)
	{
		const QString path = QString::fromStdString(file);
		if (path.endsWith(".pup", Qt::CaseInsensitive))
		{
			main_window::InstallPup(nullptr, path);
			const std::string version = utils::get_firmware_version();
			if (version.empty())
				korogame::Text("error", "RPCS3 could not use this file. It needs a complete PS3UPDAT.PUP");
			else
				korogame::Text("info", "PlayStation 3 firmware " + version + " is installed");
			return version.empty();
		}
		if (!rpcs3::utils::install_pkg(file, false))
		{
			korogame::Text("error", "RPCS3 could not install this package");
			return 1;
		}
		korogame::Text("info", "Installed");
		return 0;
	}

	void Handle(const korogame::Command& c)
	{
		if (c.name == "pause")
			Emu.Pause();
		else if (c.name == "resume")
			Emu.Resume();
		else if (c.name == "reset")
		{
			// Restart() waits for the end of the game in this thread, which the end itself needs. So it ends
			// like at "stop", and starts again as soon as that is done.
			s_again = true;
			Emu.GracefulShutdown(false, true);
		}
		else if (c.name == "stop" || c.name == "park")
		{
			s_again = false;
			Emu.GracefulShutdown(false, true);
		}
		else if (c.name == "save" || c.name == "load")
			korogame::Text("info", "RPCS3 cannot do that yet: save in the game");
	}
}

int main(int argc, char** argv)
{
	korogame::Options o;
	const bool good = korogame::Parse(argc, argv, o);
	// RPCS3 fixes its folders before main begins, so they have to be there from the start.
	if (const char* now = ::getenv("XDG_CONFIG_HOME"); good && !o.version && (!now || o.data != now))
	{
		::setenv("XDG_CONFIG_HOME", o.data.c_str(), 1);
		::setenv("XDG_CACHE_HOME", (o.data + "/cache").c_str(), 1);
		::execv("/proc/self/exe", argv);
		return 1;
	}
	korogame::TakeOutput();
	if (!good)
	{
		std::fprintf(stderr, "usage: rpcs3-korogame --data DIR (--install FILE | GAME)\n");
		return 2;
	}
	if (o.version)
	{
		std::fprintf(korogame::out, "rpcs3-korogame %s\n", rpcs3::get_version().to_string().c_str());
		return 0;
	}
	::prctl(PR_SET_TIMERSLACK, 1, 0, 0, 0);
	for (const auto& [what, least] : {std::pair<int, rlim_t>{RLIMIT_NOFILE, 4096}, {RLIMIT_MEMLOCK, 0x80000000}})
	{
		struct ::rlimit r{};
		::getrlimit(static_cast<__rlimit_resource>(what), &r);
		r.rlim_cur = std::min<rlim_t>(std::max<rlim_t>(r.rlim_cur, least), r.rlim_max);
		::setrlimit(static_cast<__rlimit_resource>(what), &r);
	}
	ensure(thread_ctrl::is_main());
	g_headless = true; // problems go to the log, not into a window of their own
	static_cast<void>(named_thread("", [](int) {})); // the thread pool's end, before anything uses it
	const auto log = logs::make_file_listener(fs::get_log_dir() + "RPCS3.log", 256 * 1024 * 1024);
	logs::set_init({});

	Application app(argc, argv);
	app.setApplicationName("RPCS3");
	app.setOrganizationName("RPCS3");
	if (o.install.empty() && !korogame::ConnectWayland())
	{
		korogame::Text("error", "no Wayland display");
		return 1;
	}
	app.Init();
	int result = 0;
	if (!o.install.empty())
		result = Install(o.install);
	else
	{
		MapPads();
		WatchProgress();
		korogame::ReadCommands([](korogame::Command c) { InMainThread([c]() { Handle(c); }); }, []() { InMainThread([]() { Emu.GracefulShutdown(false, true); }); });
		s_game = o.game;
		QTimer::singleShot(0, &app, []() { Boot(); });
		app.exec();
		result = s_failed;
	}
	korogame::Event("exit");
	logs::listener::sync_all();
	std::fflush(nullptr);
	_exit(result); // the stdin reader may still be blocked
}
