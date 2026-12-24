#!/usr/bin/env python3
"""A pretended controller, to test Korogame in tools/nested.sh:
    controller.py "<seconds>:<button> <seconds>:<button>+ <seconds>:<button>- ..."
+ holds a button, - lets it go. Buttons: a b x y lb rb back start guide up down left right.
Korogame has to run with KOROGAME_PADS=KGTEST. Nothing is pressed before it has this controller for itself, and what
it hands on to games is taken here unless --play is given: other programs of the player, such as Steam, see nothing.
With --rumble it says that it can rumble; it never does, so only for menus.
"<seconds>:release" stops that; the next presses wait until a game has taken Korogame's controllers for itself. Emulators do not do
that by themselves (EVIOCGRAB, for example with an LD_PRELOAD helper), and it has to be released before the game starts."""
import fcntl, glob, os, struct, sys, time

KEYS = dict(a=0x130, b=0x131, x=0x133, y=0x134, lb=0x136, rb=0x137, back=0x13a, start=0x13b, guide=0x13c, ls=0x13d, rs=0x13e)
HATS = dict(left=(16, -1), right=(16, 1), up=(17, -1), down=(17, 1))
GRAB = 0x40044590
# As the xpadneo driver names an Xbox One controller over Bluetooth: the same as a wired Xbox 360 one.
PRODUCT = 0x028e

def device():
    fd = os.open("/dev/uinput", os.O_WRONLY)
    rumble = "--rumble" in sys.argv
    for kind in (1, 3) + (0x15,) * rumble: fcntl.ioctl(fd, 0x40045564, kind)
    if rumble: fcntl.ioctl(fd, 0x4004556b, 0x50)
    for k in KEYS.values(): fcntl.ioctl(fd, 0x40045565, k)
    for axis in (0, 1, 3, 4, 2, 5, 16, 17):
        low, high = (0, 255) if axis in (2, 5) else (-1, 1) if axis > 5 else (-32768, 32767)
        fcntl.ioctl(fd, 0x40045567, axis)
        fcntl.ioctl(fd, 0x401c5504, struct.pack("Hxx6i", axis, 0, low, high, 0, 0, 0))
    fcntl.ioctl(fd, 0x405c5503, struct.pack("4H80sI", 5, 0x045e, PRODUCT, 1, b"KGTEST pad", 16 * rumble))
    fcntl.ioctl(fd, 0x5501)
    return fd

def nodes(name):
    out = []
    for n in glob.glob("/sys/class/input/event*/device/name"):
        try:
            if open(n).read().strip().startswith(name): out.append("/dev/input/" + n.split("/")[4])
        except OSError: pass
    return out

def grab(path):
    fd = os.open(path, os.O_RDWR | os.O_NONBLOCK)
    try: fcntl.ioctl(fd, GRAB, 1); return fd
    except OSError: os.close(fd); return None

def taken(path):
    fd = grab(path)
    if fd is not None: os.close(fd)
    return fd is None

def send(fd, kind, code, value):
    os.write(fd, struct.pack("qqHHi", 0, 0, kind, code, value) + struct.pack("qqHHi", 0, 0, 0, 0, 0))

def player_is_there():
    # A Korogame outside of tests takes every controller, also this one, and the player would get these presses.
    for p in glob.glob("/proc/[0-9]*/comm"):
        try:
            if open(p).read().strip() == "korogame" and b"\0KOROGAME_PADS=" not in b"\0" + open(p[:-4] + "environ", "rb").read(): return True
        except OSError: pass
    return False

def main():
    if player_is_there(): sys.exit("The player's own Korogame is running: it would get these presses. Not started")
    play = "--play" in sys.argv
    steps = [s.split(":") for s in sys.argv[-1].split()]
    begin, fd = time.time(), device()
    held, released = {}, False
    while time.time() - begin < 30:
        time.sleep(0.2)
        if not play:
            for n in nodes("Korogame player"):
                try: held[n] = held.get(n) or grab(n)
                except OSError: pass # its permissions come a moment later
        mine = nodes("KGTEST pad")
        if not mine or not held and not play: continue
        try: test = grab(mine[0])
        except OSError: continue
        if test is None: break # Korogame has it
        os.close(test)
    else: sys.exit("Korogame did not take the controller")
    if not play and None in held.values(): sys.exit("another program has Korogame's controllers")
    print("taken after %.1f s" % (time.time() - begin), flush=True)
    begin = time.time()
    for at, what in steps:
        time.sleep(max(0, begin + float(at) - time.time()))
        if what == "release": # from here on a game has to take the controller for itself, otherwise nothing is pressed
            for h in held.values(): os.close(h)
            held, released = {}, True
            continue
        while released and not all(taken(n) for n in nodes("Korogame player")): time.sleep(0.1)
        name = what.rstrip("+-")
        kind, code, value = (1, KEYS[name], 1) if name in KEYS else (3, *HATS[name])
        if not what.endswith("-"): send(fd, kind, code, value)
        if what[-1] not in "+-": time.sleep(0.06)
        if not what.endswith("+"): send(fd, kind, code, 0)
        print(at, what, flush=True)
    time.sleep(60)
main()
