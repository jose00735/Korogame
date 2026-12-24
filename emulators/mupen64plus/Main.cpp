// SPDX-License-Identifier: GPL-2.0-or-later
// Korogame frontend for Mupen64Plus: loads the core and its plugins, and gives them Korogame's surface.
#include "m64p_common.h"
#include "m64p_config.h"
#include "m64p_frontend.h"
#include "m64p_types.h"
#include "korogame.h"
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <chrono>
#include <dlfcn.h>
#include <filesystem>
#include <map>
#include <set>
#include <wayland-egl.h>

namespace fs = std::filesystem;

namespace
{
void* s_core = nullptr;
ptr_CoreDoCommand Do = nullptr;
std::string s_data, s_serial, s_state;
std::atomic_uint s_frames{0}, s_vis{0};
std::atomic_bool s_parking{false};

template <typename T>
T Get(void* lib, const char* name)
{
	const auto f = reinterpret_cast<T>(dlsym(lib, name));
	if (!f)
	{
		korogame::Text("error", std::string("Mupen64Plus is incomplete: ") + name);
		_exit(1);
	}
	return f;
}

// ---- the picture
EGLDisplay s_egl = EGL_NO_DISPLAY;
EGLContext s_context = EGL_NO_CONTEXT;
EGLSurface s_surface = EGL_NO_SURFACE;
EGLConfig s_config{};
wl_egl_window* s_window = nullptr;
std::map<int, int> s_attributes;

m64p_error Quit()
{
	if (s_egl == EGL_NO_DISPLAY)
		return M64ERR_SUCCESS;
	eglMakeCurrent(s_egl, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
	if (s_surface != EGL_NO_SURFACE)
		eglDestroySurface(s_egl, s_surface);
	if (s_context != EGL_NO_CONTEXT)
		eglDestroyContext(s_egl, s_context);
	if (s_window)
		wl_egl_window_destroy(s_window);
	s_surface = EGL_NO_SURFACE, s_context = EGL_NO_CONTEXT, s_window = nullptr;
	eglTerminate(s_egl);
	s_egl = EGL_NO_DISPLAY;
	return M64ERR_SUCCESS;
}
m64p_error Init()
{
	if (s_egl != EGL_NO_DISPLAY)
		return M64ERR_SUCCESS;
	s_egl = eglGetPlatformDisplay(EGL_PLATFORM_WAYLAND_KHR, korogame::display, nullptr);
	return s_egl != EGL_NO_DISPLAY && eglInitialize(s_egl, nullptr, nullptr) && eglBindAPI(EGL_OPENGL_API) ? M64ERR_SUCCESS : M64ERR_SYSTEM_FAIL;
}
m64p_error InitMode(m64p_render_mode mode) { return mode == M64P_RENDER_OPENGL ? Init() : M64ERR_UNSUPPORTED; }
m64p_error SetMode(int, int, int, int, int)
{
	if (s_context != EGL_NO_CONTEXT)
		return M64ERR_SUCCESS; // the surface always has the size Korogame gives it
	const EGLint want[] = {EGL_SURFACE_TYPE, EGL_WINDOW_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT, EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_DEPTH_SIZE, 16, EGL_NONE};
	EGLint n = 0;
	const bool core = s_attributes[M64P_GL_CONTEXT_PROFILE_MASK] == M64P_GL_CONTEXT_PROFILE_CORE;
	const EGLint kind[] = {EGL_CONTEXT_MAJOR_VERSION, std::max(3, s_attributes[M64P_GL_CONTEXT_MAJOR_VERSION]), EGL_CONTEXT_MINOR_VERSION, std::max(3, s_attributes[M64P_GL_CONTEXT_MINOR_VERSION]),
		EGL_CONTEXT_OPENGL_PROFILE_MASK, core ? EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT : EGL_CONTEXT_OPENGL_COMPATIBILITY_PROFILE_BIT, EGL_NONE};
	if (!eglChooseConfig(s_egl, want, &s_config, 1, &n) || !n)
		return M64ERR_SYSTEM_FAIL;
	s_context = eglCreateContext(s_egl, s_config, EGL_NO_CONTEXT, kind);
	s_window = wl_egl_window_create(korogame::surface, static_cast<int>(korogame::width.load()), static_cast<int>(korogame::height.load()));
	s_surface = eglCreatePlatformWindowSurface(s_egl, s_config, s_window, nullptr);
	if (s_context == EGL_NO_CONTEXT || s_surface == EGL_NO_SURFACE || !eglMakeCurrent(s_egl, s_surface, s_surface, s_context))
		return M64ERR_SYSTEM_FAIL;
	eglSwapInterval(s_egl, 0); // the core keeps the pace, and a hidden picture must never hold it up
	return M64ERR_SUCCESS;
}
m64p_video_extension_functions s_video = {
	17,
	Init,
	Quit,
	[](m64p_2d_size* sizes, int* n) -> m64p_error {
		if (*n < 1)
			return M64ERR_INPUT_INVALID;
		sizes[0] = {korogame::width, korogame::height};
		*n = 1;
		return M64ERR_SUCCESS;
	},
	[](m64p_2d_size, int* n, int* rates) -> m64p_error {
		if (*n < 1)
			return M64ERR_INPUT_INVALID;
		rates[0] = 60;
		*n = 1;
		return M64ERR_SUCCESS;
	},
	SetMode,
	[](int w, int h, int, int bits, int mode, int flags) -> m64p_error { return SetMode(w, h, bits, mode, flags); },
	[](const char* name) -> m64p_function { return reinterpret_cast<m64p_function>(eglGetProcAddress(name)); },
	[](m64p_GLattr a, int v) -> m64p_error { s_attributes[a] = v; return M64ERR_SUCCESS; },
	[](m64p_GLattr a, int* v) -> m64p_error {
		static const std::map<int, EGLint> names = {{M64P_GL_BUFFER_SIZE, EGL_BUFFER_SIZE}, {M64P_GL_DEPTH_SIZE, EGL_DEPTH_SIZE}, {M64P_GL_RED_SIZE, EGL_RED_SIZE}, {M64P_GL_GREEN_SIZE, EGL_GREEN_SIZE},
			{M64P_GL_BLUE_SIZE, EGL_BLUE_SIZE}, {M64P_GL_ALPHA_SIZE, EGL_ALPHA_SIZE}, {M64P_GL_MULTISAMPLEBUFFERS, EGL_SAMPLE_BUFFERS}, {M64P_GL_MULTISAMPLESAMPLES, EGL_SAMPLES}};
		if (const auto it = names.find(a); it != names.end())
			return eglGetConfigAttrib(s_egl, s_config, it->second, v) ? M64ERR_SUCCESS : M64ERR_SYSTEM_FAIL;
		*v = a == M64P_GL_SWAP_CONTROL ? 0 : s_attributes[a];
		return M64ERR_SUCCESS;
	},
	[]() -> m64p_error {
		s_frames++;
		return eglSwapBuffers(s_egl, s_surface) ? M64ERR_SUCCESS : M64ERR_SYSTEM_FAIL;
	},
	[](const char*) -> m64p_error { return M64ERR_SUCCESS; },
	[]() -> m64p_error { return M64ERR_SUCCESS; },
	[](int w, int h) -> m64p_error {
		if (s_window)
			wl_egl_window_resize(s_window, w, h, 0, 0);
		return M64ERR_SUCCESS;
	},
	[]() -> uint32_t { return 0; },
	InitMode,
	[](void**, void*) -> m64p_error { return M64ERR_UNSUPPORTED; },
	[](const char**[], uint32_t*) -> m64p_error { return M64ERR_UNSUPPORTED; },
};

// ---- games
bool IsGame(const fs::path& p)
{
	std::string e = p.extension().string();
	std::transform(e.begin(), e.end(), e.begin(), [](unsigned char c) { return std::tolower(c); });
	return e == ".z64" || e == ".n64" || e == ".v64";
}
// Fills in the four letters of the game, its name, and whether it runs at 50 pictures a second.
bool Open(const std::string& path, std::string& serial, std::string& title, bool& pal)
{
	std::ifstream f(path, std::ios::binary);
	std::string rom((std::istreambuf_iterator<char>(f)), {});
	if (rom.size() < 0x1000 || rom.size() > 256u << 20 || Do(M64CMD_ROM_OPEN, static_cast<int>(rom.size()), rom.data()) != M64ERR_SUCCESS)
		return false;
	m64p_rom_header header{};
	m64p_rom_settings settings{};
	Do(M64CMD_ROM_GET_HEADER, sizeof(header), &header);
	Do(M64CMD_ROM_GET_SETTINGS, sizeof(settings), &settings);
	const char* raw = reinterpret_cast<const char*>(&header);
	serial.assign(raw + 0x3B, 4);
	if (!std::all_of(serial.begin(), serial.end(), [](unsigned char c) { return std::isalnum(c); }))
		serial = std::string(settings.MD5).substr(0, 8);
	pal = std::strchr("DFIPSUXY", raw[0x3E]) && raw[0x3E];
	title = settings.goodname;
	if (title.empty() || title.ends_with("(unknown rom)"))
		title = fs::path(path).stem().string();
	title = title.substr(0, title.find_first_of("([")); // "Name (E) [!]"
	while (title.ends_with(' '))
		title.pop_back();
	return true;
}
int List(const std::vector<std::string>& dirs)
{
	std::set<std::string> seen;
	for (const auto& dir : dirs)
	{
		std::error_code ec;
		for (fs::recursive_directory_iterator it(dir, fs::directory_options::skip_permission_denied, ec), end; !ec && it != end; it.increment(ec))
		{
			std::error_code no;
			std::string serial, title;
			bool pal = false;
			if (!it->is_regular_file(no) || !IsGame(it->path()) || !Open(it->path().string(), serial, title, pal))
				continue;
			Do(M64CMD_ROM_CLOSE, 0, nullptr);
			if (seen.insert(it->path().string()).second)
				korogame::Game(it->path().string(), serial, title, "n64");
		}
	}
	return 0;
}

// ---- settings
void Set(const std::string& section, const std::string& name, const std::string& value)
{
	static const auto open = Get<ptr_ConfigOpenSection>(s_core, "ConfigOpenSection");
	static const auto type = Get<ptr_ConfigGetParameterType>(s_core, "ConfigGetParameterType");
	static const auto set = Get<ptr_ConfigSetParameter>(s_core, "ConfigSetParameter");
	m64p_handle h = nullptr;
	if (open(section.c_str(), &h) != M64ERR_SUCCESS)
		return;
	m64p_type t = M64TYPE_STRING;
	if (type(h, name.c_str(), &t) != M64ERR_SUCCESS && (value == "true" || value == "false"))
		t = M64TYPE_BOOL;
	const int whole = t == M64TYPE_BOOL ? value == "true" || value == "1" : std::atoi(value.c_str());
	const float part = std::strtof(value.c_str(), nullptr);
	set(h, name.c_str(), t, t == M64TYPE_STRING ? static_cast<const void*>(value.c_str()) : t == M64TYPE_FLOAT ? static_cast<const void*>(&part) : &whole);
}

// ---- playing
std::string Slot(const std::string& n) { return s_data + "/states/" + s_serial + "_" + n + ".st"; }
void Save(const std::string& path)
{
	Do(M64CMD_STATE_SAVE, 1, const_cast<char*>(path.c_str()));
}
void Changed(void*, m64p_core_param what, int value)
{
	if (what == M64CORE_EMU_STATE && value == M64EMU_PAUSED)
		korogame::Event("paused");
	else if (what == M64CORE_EMU_STATE && value == M64EMU_RUNNING && s_vis)
		korogame::Event("resumed");
	else if (what == M64CORE_STATE_SAVECOMPLETE)
	{
		if (!value)
			korogame::Text("error", "the spot could not be saved");
		if (s_parking)
			Do(M64CMD_STOP, 0, nullptr);
	}
	else if (what == M64CORE_STATE_LOADCOMPLETE && !value)
		korogame::Text("error", "the saved spot could not be loaded");
}
void Frame(unsigned)
{
	if (s_vis++ == 0)
	{
		korogame::Event("started");
		if (!s_state.empty())
			Do(M64CMD_STATE_LOAD, 0, s_state.data());
	}
}
void Log(void* who, int level, const char* text)
{
	if (level <= M64MSG_INFO)
		std::fprintf(stderr, "%s: %s\n", static_cast<const char*>(who), text);
}
} // namespace

int main(int argc, char** argv)
{
	korogame::TakeOutput();
	korogame::Options o;
	if (!korogame::Parse(argc, argv, o))
	{
		std::fprintf(stderr, "usage: mupen64plus-korogame --data DIR (--list --dir DIR... | GAME)\n");
		return 2;
	}
	std::error_code ec;
	const std::string here = fs::read_symlink("/proc/self/exe", ec).parent_path().string();
	s_core = dlopen((here + "/libmupen64plus.so.2").c_str(), RTLD_NOW);
	if (!s_core)
	{
		korogame::Text("error", dlerror());
		return 1;
	}
	if (o.version)
	{
		int version = 0;
		Get<ptr_PluginGetVersion>(s_core, "PluginGetVersion")(nullptr, &version, nullptr, nullptr, nullptr);
		std::fprintf(korogame::out, "mupen64plus-korogame %d.%d.%d\n", version >> 16, (version >> 8) & 255, version & 255);
		return 0;
	}
	s_data = o.data, s_state = o.state;
	fs::create_directories(s_data + "/states", ec);
	fs::create_directories(s_data + "/save", ec);
	setenv("XDG_DATA_HOME", s_data.c_str(), 1);
	setenv("XDG_CACHE_HOME", (s_data + "/cache").c_str(), 1);
	static char core[] = "core", plugin[] = "plugin";
	Do = Get<ptr_CoreDoCommand>(s_core, "CoreDoCommand");
	if (Get<ptr_CoreStartup>(s_core, "CoreStartup")(0x020001, s_data.c_str(), (here + "/data").c_str(), core, Log, nullptr, Changed) != M64ERR_SUCCESS)
	{
		korogame::Text("error", "Mupen64Plus could not start");
		return 1;
	}
	if (o.list)
	{
		const int r = List(o.dirs);
		std::fflush(nullptr);
		_exit(r);
	}
	if (!korogame::ConnectWayland())
	{
		korogame::Text("error", "no Wayland display");
		return 1;
	}
	std::string title;
	bool pal = false;
	if (!Open(o.game, s_serial, title, pal))
	{
		korogame::Text("error", "this is not a Nintendo 64 game, or the file is damaged");
		return 1;
	}
	korogame::Event("starting");
	korogame::Emit("{\"event\":\"game\",\"text\":" + korogame::Json(title) + ",\"serial\":" + korogame::Json(s_serial) + "}");
	Get<ptr_CoreOverrideVidExt>(s_core, "CoreOverrideVidExt")(&s_video);
	const auto attach = Get<ptr_CoreAttachPlugin>(s_core, "CoreAttachPlugin");
	void (*key)(unsigned, int) = nullptr;
	std::vector<std::pair<m64p_plugin_type, void*>> plugins;
	for (const auto& [type, name] : {std::pair{M64PLUGIN_INPUT, "input-korogame"}, {M64PLUGIN_GFX, "video-GLideN64"}, {M64PLUGIN_AUDIO, "audio-sdl"}, {M64PLUGIN_RSP, "rsp-hle"}})
	{
		void* lib = dlopen((here + "/mupen64plus-" + name + ".so").c_str(), RTLD_NOW | RTLD_LOCAL);
		if (!lib || Get<ptr_PluginStartup>(lib, "PluginStartup")(s_core, plugin, Log) != M64ERR_SUCCESS)
		{
			korogame::Text("error", std::string("Mupen64Plus could not load ") + name);
			_exit(1);
		}
		if (type == M64PLUGIN_INPUT)
		{
			key = Get<void (*)(unsigned, int)>(lib, "KorogameKey");
			if (!Get<int (*)()>(lib, "KorogameSound")())
			{
				setenv("SDL_AUDIODRIVER", "dummy", 1);
				setenv("SDL_AUDIO_DRIVER", "dummy", 1);
				korogame::Text("info", "No sound output was found: the game runs without sound");
			}
		}
		plugins.emplace_back(type, lib);
	}
	// After the plugins, which define what kind of value each setting is.
	Set("Core", "SaveSRAMPath", s_data + "/save/");
	Set("Core", "SaveStatePath", s_data + "/states/");
	Set("Core", "OnScreenDisplay", "false");
	Set("Video-General", "Fullscreen", "false");
	Set("Video-General", "ScreenWidth", std::to_string(korogame::width));
	Set("Video-General", "ScreenHeight", std::to_string(korogame::height));
	for (const auto& [k, v] : o.set)
	{
		const auto [section, name] = korogame::Split(k);
		Set(section, name, v);
	}
	Get<ptr_ConfigSaveFile>(s_core, "ConfigSaveFile")();
	for (const auto& [type, lib] : plugins)
		if (attach(type, lib) != M64ERR_SUCCESS)
		{
			korogame::Text("error", "Mupen64Plus does not accept one of its plugins");
			_exit(1);
		}
	Do(M64CMD_SET_FRAME_CALLBACK, 0, reinterpret_cast<void*>(Frame));

	std::atomic_bool gone{false};
	const auto stop = [&]() {
		// Refused until the game runs.
		for (int i = 0; i < 100 && !gone && Do(M64CMD_STOP, 0, nullptr) != M64ERR_SUCCESS; i++)
			usleep(50000);
	};
	korogame::ReadCommands(
		[&](korogame::Command c) {
			if (c.name == "key")
			{
				const auto [code, down] = c.Pair();
				key(code, static_cast<int>(down));
			}
			else if (c.name == "pause" || c.name == "resume")
				Do(c.name == "pause" ? M64CMD_PAUSE : M64CMD_RESUME, 0, nullptr);
			else if (c.name == "reset")
				Do(M64CMD_RESET, 1, nullptr);
			else if (c.name == "stop" || (c.name == "park" && !s_vis))
				stop();
			else if (c.name == "park")
			{
				s_parking = true; // Changed() stops once it is written; a paused core writes nothing
				Save(Slot("resume"));
				Do(M64CMD_RESUME, 0, nullptr);
			}
			else if (c.name == "save")
				Save(Slot(c.rest.empty() ? "1" : c.rest));
			else if (c.name == "load")
				Do(M64CMD_STATE_LOAD, 0, Slot(c.rest.empty() ? "1" : c.rest).data());
			else if (c.name == "size")
			{
				int size = static_cast<int>(korogame::width << 16 | korogame::height);
				Do(M64CMD_CORE_STATE_SET, M64CORE_VIDEO_SIZE, &size);
			}
		},
		stop);
	std::thread([&]() {
		while (!gone)
		{
			const unsigned frames = s_frames, vis = s_vis;
			sleep(1);
			if (s_vis != vis)
				korogame::Perf(s_frames - frames, (s_vis - vis) * 100.0 / (pal ? 50 : 60));
		}
	}).detach();
	const m64p_error result = Do(M64CMD_EXECUTE, 0, nullptr);
	gone = true;
	if (result != M64ERR_SUCCESS)
		korogame::Text("error", "the game could not be started");
	Do(M64CMD_ROM_CLOSE, 0, nullptr);
	korogame::Event("exit");
	std::fflush(nullptr);
	_exit(result != M64ERR_SUCCESS); // the other threads may still be waiting
}
