"""Optional Windows diagnostics between probes. No sampling while a probe runs."""
from contextlib import contextmanager
import ctypes
import json
import sys
import uuid


def power_mode(getter):
    # Only disclose the three standard modes. A custom GUID can identify a host.
    if getter is None:
        return None
    value = (ctypes.c_ubyte * 16)()
    if getter(ctypes.byref(value)) != 0:
        return None
    mode = str(uuid.UUID(bytes_le=bytes(value)))
    return {"961cc777-2547-4f9d-8174-7d86181b8a7a": "efficiency",
            "00000000-0000-0000-0000-000000000000": "balanced",
            "ded574b5-45a0-4f42-8737-46345c09c238": "performance"}.get(mode, "other")


def snapshot():
    if sys.platform != "win32":
        return {}, None
    kernel = ctypes.WinDLL("kernel32")
    state = {}
    # SYSTEM_POWER_STATUS. Do not retain battery charge or lifetime.
    status = (ctypes.c_ubyte * 12)()
    if kernel.GetSystemPowerStatus(ctypes.byref(status)):
        state["supply"] = {1: "ac", 0: "dc"}.get(status[0])
        state["energy_saver"] = {1: True, 0: False}.get(status[3])
    try:
        power = ctypes.WinDLL("powrprof")
        if state.get("supply"):
            name = "PowerGetUserConfigured" + state["supply"].upper() + "PowerMode"
            state["configured"] = power_mode(getattr(power, name, None))
        state["overlay"] = power_mode(getattr(power, "PowerGetEffectiveOverlayScheme", None))
    except OSError:
        pass
    clocks = [ctypes.c_uint64() for _ in range(3)]
    if kernel.GetSystemTimes(*(ctypes.byref(x) for x in clocks)):
        return state, tuple(x.value for x in clocks)
    return state, None


def cpu_percent(before, after):
    """GetSystemTimes includes idle in kernel time. This includes the probe."""
    if before is None or after is None:
        return None
    idle, kernel, user = (b - a for a, b in zip(before, after))
    total = kernel + user
    if min(idle, kernel, user) < 0 or total == 0 or idle > total:
        return None
    return round(100.0 * (total - idle) / total, 3)


@contextmanager
def record(path, read=snapshot):
    with path.open("x", encoding="utf-8") as stream:
        start, before = read()
        completed = False
        try:
            yield
            completed = True
        finally:
            end, after = read()
            json.dump(dict(diagnostic_only=True, completed=completed, start=start, end=end,
                           system_cpu_percent=cpu_percent(before, after)), stream, allow_nan=False)
            stream.write("\n")
