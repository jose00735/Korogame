// SPDX-License-Identifier: GPL-3.0-or-later
// What every emulator started by Korogame has in common.
//
// Korogame starts the program with a private Wayland connection, shows its one surface inside its own
// screen, sends one command per line on stdin and reads one JSON object per line from stdout:
//   commands  key <usb code> <0|1>, pause, resume, reset, stop, park, save <n>, load <n>, size <w> <h>
//   events    started, exit, error {text}, info {text}, game {text, serial}, pad {id, text}, perf {fps, speed}
// Closing stdin means: save what has to be saved, and leave.
#pragma once
#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <fstream>
#include <functional>
#include <chrono>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unistd.h>
#include <utility>
#include <vector>
#include <wayland-client.h>

namespace korogame
{
struct Options
{
	std::string data, state, game, install;
	std::vector<std::string> dirs;
	std::vector<std::pair<std::string, std::string>> set; // Section/Key, value
	bool list = false, version = false;
};
inline std::atomic<unsigned> width{1920}, height{1080};
inline wl_display* display = nullptr;
inline wl_compositor* compositor = nullptr;
inline wl_surface* surface = nullptr;
inline FILE* out = nullptr;

// ---- events
inline std::string Json(std::string_view s)
{
	std::string r = "\"";
	for (const char c : s)
	{
		if (c == '"' || c == '\\')
			(r += '\\') += c;
		else if (static_cast<unsigned char>(c) < 0x20)
		{
			char b[8];
			std::snprintf(b, sizeof(b), "\\u%04x", static_cast<unsigned>(c));
			r += b;
		}
		else
			r += c;
	}
	return r + '"';
}
inline void Emit(const std::string& line)
{
	static std::mutex mutex;
	std::lock_guard lock(mutex);
	std::fprintf(out, "%s\n", line.c_str());
	std::fflush(out);
}
inline void Event(const char* name) { Emit(std::string("{\"event\":\"") + name + "\"}"); }
inline void Text(const char* name, std::string_view text) { Emit(std::string("{\"event\":\"") + name + "\",\"text\":" + Json(text) + "}"); }
inline void Perf(double fps, double speed)
{
	char b[96];
	std::snprintf(b, sizeof(b), "{\"event\":\"perf\",\"fps\":%.1f,\"speed\":%.1f}", fps, speed);
	Emit(b);
}
// What is being prepared before there is a picture. At most ten a second, and always the last one.
inline void Progress(std::string_view text, size_t done, size_t total)
{
	static std::mutex mutex;
	static std::chrono::steady_clock::time_point last{};
	std::lock_guard lock(mutex);
	const auto now = std::chrono::steady_clock::now();
	if (done < total && now - last < std::chrono::milliseconds(100))
		return;
	last = now;
	Emit("{\"event\":\"progress\",\"text\":" + Json(text) + ",\"done\":" + std::to_string(done) + ",\"total\":" + std::to_string(total) + "}");
}
// One line of --list.
inline void Game(std::string_view path, std::string_view serial, std::string_view title, const char* platform)
{
	Emit("{\"path\":" + Json(path) + ",\"serial\":" + Json(serial) + ",\"title\":" + Json(title) + ",\"title_en\":\"\",\"crc\":\"\",\"platform\":\"" + platform + "\"}");
}

// ---- start
// stdout belongs to Korogame; the emulator's own log goes to stderr.
inline void TakeOutput()
{
	out = fdopen(dup(STDOUT_FILENO), "w");
	dup2(STDERR_FILENO, STDOUT_FILENO);
}
inline bool Parse(int argc, char** argv, Options& o)
{
	for (int i = 1; i < argc; i++)
	{
		const std::string a = argv[i];
		const char* next = i + 1 < argc ? argv[i + 1] : nullptr;
		if (a == "--version")
			o.version = true;
		else if (a == "--list")
			o.list = true;
		else if (a.starts_with("--") && !next)
			return false;
		else if (a == "--data")
			o.data = argv[++i];
		else if (a == "--dir")
			o.dirs.emplace_back(argv[++i]);
		else if (a == "--state")
			o.state = argv[++i];
		else if (a == "--install")
			o.install = argv[++i];
		else if (a == "--size")
		{
			unsigned w = 0, h = 0;
			if (std::sscanf(argv[++i], "%ux%u", &w, &h) == 2 && w && h)
				width = w, height = h;
		}
		else if (a == "--set")
		{
			const std::string kv = argv[++i];
			const size_t eq = kv.find('=');
			if (eq == std::string::npos || kv.rfind('/', eq) == std::string::npos)
				return false;
			o.set.emplace_back(kv.substr(0, eq), kv.substr(eq + 1));
		}
		else
			o.game = a;
	}
	return o.version || (!o.data.empty() && (o.list || !o.install.empty() || !o.game.empty()));
}
inline std::pair<std::string, std::string> Split(const std::string& key)
{
	const size_t slash = key.rfind('/');
	return {key.substr(0, slash), key.substr(slash + 1)};
}

inline bool ConnectWayland()
{
	display = wl_display_connect(nullptr);
	if (!display)
		return false;
	static const wl_registry_listener listener = {
		[](void*, wl_registry* reg, uint32_t name, const char* iface, uint32_t version) {
			if (std::string_view(iface) == "wl_compositor")
				compositor = static_cast<wl_compositor*>(wl_registry_bind(reg, name, &wl_compositor_interface, std::min(version, 4u)));
		},
		[](void*, wl_registry*, uint32_t) {}};
	wl_registry_add_listener(wl_display_get_registry(display), &listener, nullptr);
	wl_display_roundtrip(display);
	if (!compositor)
		return false;
	surface = wl_compositor_create_surface(compositor);
	wl_display_flush(display);
	return surface != nullptr;
}

// ---- commands
struct Command
{
	std::string name, rest;
	int Number(int fallback = 0) const { return rest.empty() ? fallback : std::atoi(rest.c_str()); }
	// Two numbers, as in "key 40 1" and "size 1920 1080".
	std::pair<unsigned, unsigned> Pair() const
	{
		unsigned a = 0, b = 0;
		std::sscanf(rest.c_str(), "%u %u", &a, &b);
		return {a, b};
	}
};
// Calls `run` for every line, on its own thread, and `gone` when Korogame closed the connection.
inline void ReadCommands(std::function<void(Command)> run, std::function<void()> gone)
{
	std::thread([run = std::move(run), gone = std::move(gone)]() {
		// Plain read(): stdio would hold a lock while waiting, and a shutdown flushes all of stdio.
		std::string text;
		char part[512];
		for (ssize_t n; (n = read(STDIN_FILENO, part, sizeof(part))) > 0;)
		{
			text.append(part, static_cast<size_t>(n));
			for (size_t end; (end = text.find('\n')) != std::string::npos; text.erase(0, end + 1))
			{
				const std::string line = text.substr(0, end);
				const size_t space = line.find(' ');
				Command c{line.substr(0, space), space == std::string::npos ? "" : line.substr(space + 1)};
				if (c.name == "size")
					if (const auto [w, h] = c.Pair(); w && h)
						width = w, height = h;
				run(std::move(c));
			}
		}
		gone();
	}).detach();
}

// Work for one certain thread.
class Queue
{
public:
	void Push(std::function<void()> fn)
	{
		{
			std::lock_guard lock(m_mutex);
			m_list.push_back(std::move(fn));
		}
		m_wake.notify_one();
	}
	void PushAndWait(std::function<void()> fn)
	{
		std::atomic_bool done{false};
		Push([&]() { fn(); done = true; done.notify_all(); });
		done.wait(false);
	}
	void Run()
	{
		std::unique_lock lock(m_mutex);
		while (!m_list.empty())
		{
			auto fn = std::move(m_list.front());
			m_list.pop_front();
			lock.unlock();
			fn();
			lock.lock();
		}
	}
	// Until there is something to do, but not longer than this.
	void Wait(int ms)
	{
		std::unique_lock lock(m_mutex);
		m_wake.wait_for(lock, std::chrono::milliseconds(ms), [this]() { return !m_list.empty(); });
	}

private:
	std::mutex m_mutex;
	std::condition_variable m_wake;
	std::deque<std::function<void()>> m_list;
};

// ---- controllers
// Korogame gives every player one virtual controller, named by its address. The player for a device
// such as /dev/input/event25, counted from 0; -1 for any other controller.
inline int PlayerOf(const char* device)
{
	const std::string path = device ? device : "";
	const size_t slash = path.rfind('/');
	std::ifstream f("/sys/class/input/" + path.substr(slash == std::string::npos ? 0 : slash + 1) + "/device/phys");
	std::string address;
	std::getline(f, address);
	constexpr std::string_view ours = "korogame/player";
	return address.starts_with(ours) ? std::atoi(address.c_str() + ours.size()) - 1 : -1;
}
} // namespace korogame
