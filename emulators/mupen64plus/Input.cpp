// SPDX-License-Identifier: GPL-2.0-or-later
// Mupen64Plus input plugin for Korogame: its virtual controllers, by player, and the keyboard for player 1.
// On its own, because the names Mupen64Plus wants here are the same as in the other plugins.
#define M64P_PLUGIN_PROTOTYPES 1
#include "m64p_common.h"
#include "m64p_plugin.h"
#include "korogame.h"
#include <SDL3/SDL.h>
#include <array>
#include <cmath>

namespace
{
std::array<SDL_Gamepad*, 4> s_pads{};
std::array<std::atomic_bool, SDL_SCANCODE_COUNT> s_keys{};
std::mutex s_mutex;
Uint64 s_looked = 0;
CONTROL* s_controls = nullptr;

void Look()
{
	SDL_UpdateGamepads();
	if (s_looked && SDL_GetTicks() - s_looked < 1000)
		return;
	s_looked = SDL_GetTicks();
	for (auto& p : s_pads)
		if (p && !SDL_GamepadConnected(p))
			SDL_CloseGamepad(p), p = nullptr;
	int n = 0;
	SDL_JoystickID* ids = SDL_GetGamepads(&n);
	for (int i = 0; i < n; i++)
	{
		const int player = korogame::PlayerOf(SDL_GetGamepadPathForID(ids[i]));
		if (player >= 0 && player < 4 && !s_pads[player])
			s_pads[player] = SDL_OpenGamepad(ids[i]);
	}
	SDL_free(ids);
}
int Axis(SDL_Gamepad* p, SDL_GamepadAxis a) { return p ? SDL_GetGamepadAxis(p, a) : 0; }
bool Down(SDL_Gamepad* p, SDL_GamepadButton b) { return p && SDL_GetGamepadButton(p, b); }

// The console's stick reaches about 80, and games were made for its eight-sided edge.
void Stick(int x, int y, BUTTONS* b)
{
	const double dx = x / 32767.0, dy = y / 32767.0, length = std::hypot(dx, dy);
	constexpr double dead = 0.12;
	if (length < dead)
		return;
	const double reach = std::min(1.0, (length - dead) / (0.95 - dead)) * 80.0 / length;
	b->X_AXIS = static_cast<int>(std::lround(dx * reach));
	b->Y_AXIS = static_cast<int>(std::lround(-dy * reach));
}
} // namespace

extern "C" {
EXPORT m64p_error CALL PluginStartup(m64p_dynlib_handle, void*, void (*)(void*, int, const char*))
{
	SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, "1");
	return SDL_InitSubSystem(SDL_INIT_GAMEPAD) ? M64ERR_SUCCESS : M64ERR_SYSTEM_FAIL;
}
EXPORT m64p_error CALL PluginShutdown(void) { return M64ERR_SUCCESS; }
EXPORT m64p_error CALL PluginGetVersion(m64p_plugin_type* type, int* version, int* api, const char** name, int* capabilities)
{
	if (type) *type = M64PLUGIN_INPUT;
	if (version) *version = 0x010000;
	if (api) *api = 0x020100;
	if (name) *name = "Korogame input";
	if (capabilities) *capabilities = 0;
	return M64ERR_SUCCESS;
}
EXPORT void CALL InitiateControllers(CONTROL_INFO info)
{
	std::lock_guard lock(s_mutex);
	s_controls = info.Controls;
	Look();
	// Games ask only once, at their start.
	for (int i = 0; i < 4; i++)
	{
		s_controls[i].Present = i == 0 || s_pads[i];
		s_controls[i].RawData = 0;
		s_controls[i].Plugin = PLUGIN_MEMPAK;
		s_controls[i].Type = CONT_TYPE_STANDARD;
	}
}
EXPORT void CALL GetKeys(int player, BUTTONS* b)
{
	std::lock_guard lock(s_mutex);
	b->Value = 0;
	if (player < 0 || player > 3)
		return;
	if (player == 0)
		Look();
	SDL_Gamepad* p = s_pads[player];
	const int cx = Axis(p, SDL_GAMEPAD_AXIS_RIGHTX), cy = Axis(p, SDL_GAMEPAD_AXIS_RIGHTY);
	constexpr int far = 14000;
	b->A_BUTTON = Down(p, SDL_GAMEPAD_BUTTON_SOUTH);
	b->B_BUTTON = Down(p, SDL_GAMEPAD_BUTTON_WEST);
	b->Z_TRIG = Axis(p, SDL_GAMEPAD_AXIS_LEFT_TRIGGER) > 8000;
	b->L_TRIG = Down(p, SDL_GAMEPAD_BUTTON_LEFT_SHOULDER);
	b->R_TRIG = Down(p, SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER) || Axis(p, SDL_GAMEPAD_AXIS_RIGHT_TRIGGER) > 8000;
	b->START_BUTTON = Down(p, SDL_GAMEPAD_BUTTON_START);
	b->U_DPAD = Down(p, SDL_GAMEPAD_BUTTON_DPAD_UP);
	b->D_DPAD = Down(p, SDL_GAMEPAD_BUTTON_DPAD_DOWN);
	b->L_DPAD = Down(p, SDL_GAMEPAD_BUTTON_DPAD_LEFT);
	b->R_DPAD = Down(p, SDL_GAMEPAD_BUTTON_DPAD_RIGHT);
	b->U_CBUTTON = cy < -far || Down(p, SDL_GAMEPAD_BUTTON_NORTH);
	b->D_CBUTTON = cy > far;
	b->L_CBUTTON = cx < -far;
	b->R_CBUTTON = cx > far || Down(p, SDL_GAMEPAD_BUTTON_EAST);
	Stick(Axis(p, SDL_GAMEPAD_AXIS_LEFTX), Axis(p, SDL_GAMEPAD_AXIS_LEFTY), b);
	if (player)
		return;
	const auto key = [](SDL_Scancode k) { return s_keys[k].load(); };
	b->A_BUTTON |= key(SDL_SCANCODE_X);
	b->B_BUTTON |= key(SDL_SCANCODE_C);
	b->Z_TRIG |= key(SDL_SCANCODE_Z);
	b->L_TRIG |= key(SDL_SCANCODE_Q);
	b->R_TRIG |= key(SDL_SCANCODE_E);
	b->START_BUTTON |= key(SDL_SCANCODE_RETURN);
	b->U_CBUTTON |= key(SDL_SCANCODE_I);
	b->D_CBUTTON |= key(SDL_SCANCODE_K);
	b->L_CBUTTON |= key(SDL_SCANCODE_J);
	b->R_CBUTTON |= key(SDL_SCANCODE_L);
	if (const int x = key(SDL_SCANCODE_RIGHT) - key(SDL_SCANCODE_LEFT))
		b->X_AXIS = x * 80;
	if (const int y = key(SDL_SCANCODE_UP) - key(SDL_SCANCODE_DOWN))
		b->Y_AXIS = y * 80;
}
EXPORT void CALL ControllerCommand(int, unsigned char*) {}
EXPORT void CALL ReadController(int, unsigned char*) {}
EXPORT int CALL RomOpen(void) { return 1; }
EXPORT void CALL RomClosed(void) {}
EXPORT void CALL SDL_KeyDown(int, int) {}
EXPORT void CALL SDL_KeyUp(int, int) {}
// From Main.cpp, before the sound plugin starts. The console's speed comes from its sound: without any loudspeaker
// the game would stand still. It is here because SDL 3 must not be seen by the sound plugin, which uses SDL 2.
__attribute__((visibility("default"))) int KorogameSound(void)
{
	if (!SDL_InitSubSystem(SDL_INIT_AUDIO))
		return 0;
	const SDL_AudioDeviceID id = SDL_OpenAudioDevice(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, nullptr);
	SDL_CloseAudioDevice(id);
	SDL_QuitSubSystem(SDL_INIT_AUDIO);
	return id != 0;
}
// From Main.cpp: a key, by its USB number.
__attribute__((visibility("default"))) void KorogameKey(unsigned code, int down)
{
	if (code < s_keys.size())
		s_keys[code] = down != 0;
}
}
