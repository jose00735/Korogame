#!/usr/bin/env python3
"""A pretended Bluetooth and Wi-Fi service (BlueZ, NetworkManager) for tools/nested.sh, on the bus of
DBUS_SYSTEM_BUS_ADDRESS. The password of its network Test is "correct horse". Every call is printed."""
import os, sys, gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
V = GLib.Variant
if "nested" not in os.environ.get("DBUS_SYSTEM_BUS_ADDRESS", ""): sys.exit("only for the bus of nested.sh")
bus = Gio.DBusConnection.new_for_address_sync(os.environ["DBUS_SYSTEM_BUS_ADDRESS"],
    Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
objects = {}   # path: {interface: {property: Variant}}
def say(*a): print(*a, flush=True)
ADAPTER, PAD, BOX = "/org/bluez/hci0", "/org/bluez/hci0/dev_AA", "/org/bluez/hci0/dev_BB"
NM = "org.freedesktop.NetworkManager"; ROOT = "/org/freedesktop/NetworkManager"
# KG_NO_ADAPTER=1: it is lost until korogame-bluetooth.service starts. KG_NO_ADAPTER=2: that is not allowed either.
lost = os.environ.get("KG_NO_ADAPTER", "")
objects["/org/bluez"] = {"org.bluez.AgentManager1": {}}
objects[ADAPTER] = {"org.bluez.Adapter1": {"Powered": V("b", True), "Discovering": V("b", False)}}
def device(name, icon, rssi, kind=0): return {"org.bluez.Device1": {"Class": V("u", kind), "Name": V("s", name), "Alias": V("s", name), "Icon": V("s", icon), "Paired": V("b", False), "Connected": V("b", False), "Trusted": V("b", False), "RSSI": V("n", rssi)}}
OTHERS = [("Work Keyboard", "input-keyboard", -60, 0x2540), ("Her Phone", "phone", -45, 0x5a020c), ("[TV] Neighbour", "", -80, 0x08043c)]
agent = []; tries = {}
def ap(name, power, rsn, flags=1): return {NM + ".AccessPoint": {"Ssid": V("ay", name.encode()), "Strength": V("y", power), "Flags": V("u", flags), "WpaFlags": V("u", 0), "RsnFlags": V("u", rsn)}}
objects[ROOT] = {NM: {"WirelessEnabled": V("b", True)}}
objects["/dev/1"] = {NM + ".Device": {"DeviceType": V("u", 2), "State": V("u", 30), "StateReason": V("(uu)", (30, 0))}, NM + ".Device.Wireless": {"ActiveAccessPoint": V("o", "/")}}
objects["/ap/1"], objects["/ap/2"], objects["/ap/3"] = ap("Test", 80, 0x188), ap("Cafe", 40, 0, 0), ap("Company", 30, 0x288)
objects[ROOT + "/Settings"] = {NM + ".Settings": {}}
saved = {}
def state(n, why=0): objects["/dev/1"][NM + ".Device"].update(State=V("u", n), StateReason=V("(uu)", (n, why)))
def later(ms, f): GLib.timeout_add(ms, lambda: f() and False)
def error(inv, name, text): inv.return_dbus_error(name, text)

def found_again():
    global lost
    lost = ""
def call(c, sender, path, iface, method, args, inv):
    a = args.unpack(); ok = lambda sig=None, v=None: inv.return_value(V(sig, v) if sig else None)
    if iface == "org.freedesktop.DBus.Properties":
        o = objects.get(path, {})
        if method == "GetAll": return ok("(a{sv})", (o.get(a[0], {}),))
        if method == "Get": return ok("(v)", (o[a[0]][a[1]],)) if a[1] in o.get(a[0], {}) else error(inv, "org.freedesktop.DBus.Error.UnknownProperty", a[1])
        o[a[0]][a[1]] = args.get_child_value(2).get_variant(); say("set", path, a[1], a[2]); return ok()
    say(method, path, a if method not in ("AddAndActivateConnection",) else sorted(a[0]))
    if method == "GetManagedObjects": return ok("(a{oa{sa{sv}}})", ({p: i for p, i in objects.items() if p.startswith(ADAPTER) and not lost},))
    if method == "StartUnit":
        if lost == "2": return error(inv, "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired", "Interactive authentication required.")
        later(4000, found_again); return ok("(o)", ("/job/1",))
    if method == "RegisterAgent": agent[:] = [sender, a[0]]; return ok()
    if method == "StartDiscovery":
        def found(): objects.setdefault(PAD, device("Xbox Wireless Controller", "input-gaming", -50, 0x508)); [objects.setdefault(f"{ADAPTER}/dev_C{i}", device(*d)) for i, d in enumerate(OTHERS)]; objects.setdefault(BOX, device("Loud Speaker", "audio-card", -40, 0x240414))
        later(1000, found); return ok()
    if method == "RemoveDevice": objects.pop(a[0]); return ok()
    if method == "Pair":
        tries["pair"] = tries.get("pair", 0) + 1
        if tries["pair"] == 1: return error(inv, "org.bluez.Error.AuthenticationFailed", "Authentication Failed") # old keys
        def answered(con, r):
            try: con.call_finish(r); objects[path]["org.bluez.Device1"]["Paired"] = V("b", True); ok()
            except GLib.Error as e: say("refused", e.message); error(inv, "org.bluez.Error.AuthenticationRejected", "no")
        return bus.call(agent[0], agent[1], "org.bluez.Agent1", "RequestConfirmation", V("(ou)", (path, 123456)), None, 0, 5000, None, answered)
    if method == "Connect":
        tries[path] = tries.get(path, 0) + 1
        if tries[path] == 1: return error(inv, "org.bluez.Error.Failed", "br-connection-create-socket") # often the first time
        objects[path]["org.bluez.Device1"]["Connected"] = V("b", True); return ok()
    if method == "Disconnect" and path.startswith(ADAPTER): objects[path]["org.bluez.Device1"]["Connected"] = V("b", False); return ok()
    if method == "Disconnect": state(30); objects["/dev/1"][NM + ".Device.Wireless"]["ActiveAccessPoint"] = V("o", "/"); return ok()
    if method == "GetDevices": return ok("(ao)", (["/dev/1"],))
    if method == "GetAllAccessPoints": return ok("(ao)", (["/ap/1", "/ap/2", "/ap/3"],))
    if method == "ListConnections": return ok("(ao)", (list(saved),))
    if method == "GetSettings": return ok("(a{sa{sv}})", ({"802-11-wireless": {"ssid": V("ay", saved[path])}},))
    if method == "Delete": saved.pop(path); return ok()
    if method in ("AddAndActivateConnection", "ActivateConnection"):
        good = True
        if method[1] == "d":
            p = "/set/%d" % (len(saved) + 1); saved[p] = bytes(a[0]["802-11-wireless"]["ssid"])
            good = a[0].get("802-11-wireless-security", {}).get("psk", "correct horse") == "correct horse"
        state(40); later(600, lambda: state(60 if good else 120, 0 if good else 7))
        if good: later(1200, lambda: (state(100), objects["/dev/1"][NM + ".Device.Wireless"].update(ActiveAccessPoint=V("o", a[2] if a[2] != "/" else "/ap/1"))))
        return ok("(oo)", (p, "/active")) if method[1] == "d" else ok("(o)", ("/active",))
    ok()

M = {"org.bluez.AgentManager1": 'RegisterAgent:os: RequestDefaultAgent:o:', "org.bluez.Adapter1": "StartDiscovery:: StopDiscovery:: RemoveDevice:o:",
     "org.bluez.Device1": "Pair:: Connect:: Disconnect::", "org.freedesktop.DBus.ObjectManager": "GetManagedObjects::a{oa{sa{sv}}}",
     "org.freedesktop.systemd1.Manager": "StartUnit:ss:o",
     NM: "GetDevices::ao ActivateConnection:ooo:o AddAndActivateConnection:a{sa{sv}}oo:oo", NM + ".Device": "Disconnect::", NM + ".Device.Wireless": "GetAllAccessPoints::ao RequestScan:a{sv}:",
     NM + ".AccessPoint": "", NM + ".Settings": "ListConnections::ao", NM + ".Settings.Connection": "GetSettings::a{sa{sv}} Delete::",
     "org.freedesktop.DBus.Properties": "Get:ss:v Set:ssv: GetAll:s:a{sv}"}
def node(i, spec):
    x = f'<interface name="{i}">'
    for m in spec.split():
        n, ins, outs = m.split(":")
        x += f'<method name="{n}">' + "".join(f'<arg type="{t}" direction="in"/>' for t in types(ins)) + "".join(f'<arg type="{t}" direction="out"/>' for t in types(outs)) + "</method>"
    return x + "</interface>"
def types(s):
    out, deep, now = [], 0, ""
    for c in s:
        now += c; deep += (c in "({") - (c in ")}")
        if c != "a" and deep == 0: out.append(now); now = ""
    return out
info = {i.name: i for i in Gio.DBusNodeInfo.new_for_xml("<node>" + "".join(node(*x) for x in M.items()) + "</node>").interfaces}
# Every path answers every interface: enough here, and new devices need no registration.
for p in ["/", "/org/freedesktop/systemd1", "/org/bluez", ADAPTER, PAD, BOX, *[f"{ADAPTER}/dev_C{i}" for i in range(3)], ROOT, "/dev/1", "/ap/1", "/ap/2", "/ap/3", ROOT + "/Settings"] + ["/set/%d" % n for n in range(1, 9)]: [bus.register_object(p, i, call, None, None) for i in info.values()]
for name in ("org.bluez", "org.freedesktop.systemd1", NM): Gio.bus_own_name_on_connection(bus, name, 0, None, lambda *a: sys.exit("name lost"))
say("ready"); GLib.MainLoop().run()
