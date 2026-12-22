"""Fetch hash-pinned upstream PSReadLine without machine repository registration."""
import argparse
import hashlib
import http.client
import io
from pathlib import Path
import sys
import urllib.error
import urllib.request
import zipfile

HASHES = {
    "2.0.0": "99e34f07b930c763d58bd2ff2cc52cdd92641cc430c82b4bad22e972a3f9cf3b",
    "2.4.5": "cb9390e9733208456c234a7971d1ec4a917886c239502aab68f4b71aa4bba235",
}


def download(version):
    # The Gallery API redirects to this same public package. A runner can
    # fail at the API before receiving the redirect. Try the CDN once, only
    # on transport errors or a transient/blocked API response.
    url = "https://www.powershellgallery.com/api/v2/package/PSReadLine/" + version
    try:
        with urllib.request.urlopen(url, timeout=120) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        if error.code not in (403, 408, 429) and not 500 <= error.code < 600:
            raise
        reason = f"HTTP {error.code}"
        error.close()
    except (urllib.error.URLError, TimeoutError, ConnectionError, http.client.IncompleteRead) as error:
        reason = type(error).__name__
    print(f"PSReadLine {version}: Gallery request failed ({reason}). Trying the Gallery CDN.",
          file=sys.stderr)
    cdn = f"https://cdn.powershellgallery.com/packages/psreadline.{version}.nupkg"
    with urllib.request.urlopen(cdn, timeout=120) as response:
        return response.read()


def prepare(version, root):
    expected = HASHES[version]
    root = Path(root)
    root.mkdir(parents=True, exist_ok=True)
    archive = root / (version + ".nupkg")
    if archive.exists():
        data = archive.read_bytes()
    else:
        data = download(version)
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("Original PSReadLine package digest mismatch: " + version)
    # Validate all paths before writing even one package member.
    with zipfile.ZipFile(io.BytesIO(data)) as package:
        destination = (root / "PSReadLine" / version).resolve()
        for entry in package.infolist():
            path = (destination / entry.filename).resolve()
            if not path.is_relative_to(destination):
                raise ValueError("Unsafe package member: " + entry.filename)
        archive.write_bytes(data)
        package.extractall(destination)
    return destination / "PSReadLine.psd1"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", choices=HASHES, required=True)
    parser.add_argument("--root", required=True)
    args = parser.parse_args()
    print(prepare(args.version, args.root))
