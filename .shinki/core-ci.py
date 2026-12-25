"""Build the tested cdylib and leave staging to CoreKit."""
import argparse
import os
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--target", required=True)
parser.add_argument("--mode", choices=("standalone", "signed-input"), required=True)
parser.add_argument("--out", required=True, type=Path)
args = parser.parse_args()
# Keep the workspace and Web builds on the reviewed checkout.
kit = Path("../CoreKit")
checkout = Path("../corekit")
if checkout.is_dir():
    if not kit.exists():
        kit.symlink_to("corekit", target_is_directory=True)
    if not kit.samefile(checkout):
        parser.error("CoreKit sibling does not match the workflow checkout")
target = args.target
ios = "-apple-ios" in target
android = target.endswith("-linux-android")
if ios != (args.mode == "signed-input"):
    parser.error("iOS requires a signed input; OpenHarmony uses first-party-ohos.yml")
library = "shinki-emu-core-shinki-emu-cmvs"
os.environ["CARGO_INCREMENTAL"] = "0"
if target.endswith("-apple-darwin"):
    os.environ["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
graph = subprocess.check_output([
    "cargo", "tree", "--locked", "-p", library, "--target", target,
    "--edges", "normal,build", "--prefix", "none",
], text=True)
if any(line.startswith(("ffmpeg-next ", "ffmpeg-sys-next ", "shinki-emu-ffmpeg "))
       for line in graph.splitlines()):
    raise SystemExit("Unexpected FFmpeg dependency in the release graph")
if not (ios or android):
    subprocess.run(['cargo', 'test', '--locked', '-p', 'shinki-emu-cmvs', '--lib', '--target', target, 'audio::native_mp3::tests::'], check=True)
    subprocess.run(['cargo', 'test', '--locked', '-p', 'shinki-emu-cmvs', '--lib', '--target', target, '--features', 'dynamic-plugin-export', 'dynamic_initialize_installs_module_bridge_and_rejects_sink_replacement'], check=True)
    subprocess.run(['cargo', 'test', '--locked', '-p', 'shinki-emu-cmvs', '--lib', '--target', target, 'cpz::tests::'], check=True)
args.out.mkdir(parents=True, exist_ok=True)
command = ["cargo", "build", "--locked", "--release", "--lib", "-p", library,
           "--target", target, "--message-format=json-render-diagnostics"]
if ios:
    command[1] = "rustc"
    command.extend(["--crate-type", "cdylib", "--", "-C",
                    "link-arg=-Wl,-install_name,@rpath/shinki.emu.cmvs.framework/shinki.emu.cmvs"])
with (args.out / "cargo.jsonl").open("wb") as output:
    subprocess.run(command, stdout=output, check=True)
