"""Run a loopback-only CMVS integration with the Manager v3 catalog."""

from pathlib import Path
import base64, functools, hashlib, http.server, json, struct, subprocess, sys, threading, zipfile
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright

repo = Path(__file__).resolve().parents[1]
root = repo.parent
preview = root / "preview011"
fixtures = root / "fixtures"
manager = Path(sys.argv[1]).resolve()
metadata = Path(sys.argv[2]).resolve()
sys.path[:0] = [str(manager / "Platforms/Web"), str(metadata / ".github/scripts")]
import web
from catalog_v3 import WEB_PROFILES, snapshot


def run(*args):
    return subprocess.check_output(
        [
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-threads",
            "1",
            "-f",
            "lavfi",
            "-i",
            *args,
            "pipe:1",
        ]
    )


def media():
    audio = run(
        "sine=frequency=440:duration=2:sample_rate=48000",
        "-c:a",
        "libvorbis",
        "-f",
        "ogg",
    )
    video = run(
        "testsrc2=size=160x96:duration=2:rate=12",
        "-c:v",
        "libtheora",
        "-threads",
        "1",
        "-f",
        "ogg",
    )
    frames = 24
    header = struct.pack("<4s7I", b"MGV1", 0, len(video), len(audio), frames, 0, 1, 12)
    (fixtures / "sample.mgv").write_bytes(
        header
        + b"".join(struct.pack("<HH", 0, i) for i in range(frames))
        + audio
        + video
    )
    subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2:sample_rate=48000",
            "-ac",
            "2",
            str(fixtures / "voice.wav"),
        ],
        check=True,
    )


def revision(path):
    return subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=path, text=True
    ).strip()


def sha(b):
    return hashlib.sha256(b).hexdigest()


media()
assert revision(manager) == "7af2ec8b041349b5e312a787e1b9104527b15956"
assert revision(root / "CoreKit") == "c727bf162d479431254d859184dfad5d27778a6a"


class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


with http.server.ThreadingHTTPServer(
    ("127.0.0.1", 18867), functools.partial(Handler, directory=str(preview))
) as server:
    server.daemon_threads = True
    origin = "http://127.0.0.1:" + str(server.server_port)
    entry = web.package_core(
        repo, repo / "web/web.json", repo / "web/out", preview, origin
    )
    package = preview / "v2/shinki.emu.cmvs-web.zip"
    assert sha(package.read_bytes()) == entry["sha256"]
    with zipfile.ZipFile(package) as z:
        assert z.read("source-commit.txt").decode() == revision(repo)
        for item in json.loads(z.read("core.json"))["files"]:
            assert sha(z.read(item["path"])) == item["sha256"]
    directory = preview / "data/shinkiemu/v3"
    directory.mkdir(parents=True, exist_ok=True)
    assets = directory / "assets"
    assets.mkdir(exist_ok=True)
    asset = assets / (entry["sha256"] + ".zip")
    asset.write_bytes(package.read_bytes())
    entry["url"] = origin + "/" + asset.relative_to(preview).as_posix()
    # Private loopback catalog only. The published digest needs independent review.
    WEB_PROFILES[(entry["plugin_id"],entry["version"],entry["sha256"])] = "browser-portable-v1"
    data, index = snapshot([entry], revision(repo))
    (directory / "cores.json").write_bytes(data)
    (directory / "index.json").write_bytes(index)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    names = ["red.pb3", "blu.pb3", "cmvs.cfg", "voice.wav", "sample.mgv"]
    modes = sys.argv[3:] or [
        "scene",
        "audio",
        "movie",
        "save",
        "restore",
        "text",
        "commit",
        "reject",
        "cancel",
        "missing",
    ]
    names.extend(
        ("commit" if name in ("reject", "cancel", "missing") else name) + ".ps3"
        for name in modes
    )
    encoded = {n: base64.b64encode((fixtures / n).read_bytes()).decode() for n in names}
    print(
        json.dumps(
            dict(
                core=revision(repo),
                manager=revision(manager),
                kit=revision(root / "CoreKit"),
                entry=entry,
            )
        ),
        flush=True,
    )
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="chrome")
        page = browser.new_page(service_workers="block")
        page.route(
            "**/*",
            lambda route: (
                route.continue_()
                if urlsplit(route.request.url).netloc == urlsplit(origin).netloc
                else route.abort()
            ),
        )
        page.on(
            "dialog",
            lambda d: (
                d.accept()
                if d.type == "confirm"
                and "shinki.emu.cmvs" in d.message
                and urlsplit(origin).netloc in d.message
                else d.dismiss()
            ),
        )
        page.on("pageerror", lambda e: print("pageerror", str(e)[:200], flush=True))
        page.on("console", lambda msg: print(msg.text[:400], flush=True))
        page.goto(origin + "/shinkiemu/manager/stable/")
        page.wait_for_selector("#splash", state="detached")
        page.mouse.click(100, 100)
        result = page.evaluate(
            (repo / "web/manager-smoke.js").read_text("utf8"), [encoded, modes]
        )
        print(json.dumps(dict(chrome=browser.version, results=result)), flush=True)
        browser.close()
    server.shutdown()
