# Shell input goes through stdin, never through shell=True.
import os as _bb_os
import subprocess as _bb_process
def _blueberry_complete(prefix, line, begidx, endidx, ctx):
    try:
        result = _bb_process.run([_bb_os.environ.get("BLUEBERRY_BIN", "blueberry"),
            "complete", "--shell", "xonsh", "--stdin", "--words"],
            input=line[:endidx], encoding="utf-8", capture_output=True, timeout=1)
        return set(result.stdout.splitlines()) or None
    except (OSError, _bb_process.TimeoutExpired):
        return None
completer add blueberry _blueberry_complete start
