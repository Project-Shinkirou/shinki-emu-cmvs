"""Exercise a local Manager preview with its own catalog and Worker."""
import argparse
import base64
import json, math, struct, zlib, io, wave
from pathlib import Path
from urllib.parse import urlparse

from playwright.sync_api import sync_playwright


def fixture():
    def image(rgb):
        def chunk(name, data):
            return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
        return (bytes.fromhex("89504e470d0a1a0a")
                + chunk(b"IHDR", struct.pack(">IIBBBBB", 320, 180, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress((bytes(1) + bytes(rgb) * 320) * 180))
                + chunk(b"IEND", b""))

    tone = io.BytesIO()
    with wave.open(tone, "wb") as wav:
        wav.setparams((1, 2, 48000, 0, "NONE", ""))
        wav.writeframes(b"".join(struct.pack("<h", round(8000 * math.sin(i * math.tau * 440 / 48000)))
                                 for i in range(48000)))
    return {
        "start.raw": b"".join(struct.pack("<HHI", 0x440, 4, i) for i in (17, 42)),
        "17.png": image((64, 128, 192)),
        "42.png": image((192, 128, 64)),
        "tone.wav": tone.getvalue(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", help="Loopback Manager preview with a local v2 feed")
    args = parser.parse_args()
    url = urlparse(args.url)
    if url.scheme != "http" or url.hostname not in ("localhost", "127.0.0.1", "::1"):
        parser.error("Use a loopback HTTP preview")
    probe = Path(__file__).with_name("manager-smoke.js").read_text("utf8")
    encoded = {p: base64.b64encode(b).decode("ascii") for p,b in fixture().items()}
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="chrome")
        page = browser.new_page()
        page.route("**/*", lambda route: (
            route.continue_() if urlparse(route.request.url).netloc == url.netloc else route.abort()
        ))

        def confirm_local(dialog):
            if (
                dialog.type == "confirm"
                and "shinki.emu.cmvs" in dialog.message
                and url.netloc in dialog.message
            ):
                dialog.accept()
            else:
                dialog.dismiss()

        page.on("dialog", confirm_local)
        page.goto(args.url)
        page.wait_for_function("typeof window.shinki === 'function'")
        page.wait_for_selector("#splash", state="detached")
        events = page.evaluate(probe, encoded)
        print(json.dumps({"chrome": browser.version, "events": events}))
        browser.close()


if __name__ == "__main__":
    main()
