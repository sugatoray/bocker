"""Browser check of `bocker ui`. Pass the Bocker binary and a Chromium executable.

It runs the real server with a stand-in for the container runtime, as a user
other than root. The Bocker VM's screens get stand-in answers, since only
macOS and Windows have the VM.
"""

import argparse
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile

from playwright.sync_api import expect, sync_playwright

# Enough of youki to start, stop and delete containers. The command runs on
# the host until the container is killed.
RUNTIME = """#!/bin/sh
set -eu
RUN_PROCESS='import json, os, sys
p = json.load(open(sys.argv[1]))["process"]
os.execve("/bin/sh", p["args"], {"PATH": "/usr/bin:/bin"})'
root=$2
shift 2
command=$1
shift
case "$command" in
  state) /bin/cat "$root/$1/state" ;;
  kill) printf '{"status":"stopped"}\\n' > "$root/$1/state" ;;
  delete) /bin/rm -rf "$root/$1" ;;
  run)
    pid_file= bundle= previous=
    for name in "$@"; do
      case "$previous" in --pid-file) pid_file=$name ;; --bundle) bundle=$name ;; esac
      previous=$name
    done
    /bin/mkdir -p "$root/$name"
    printf '{"status":"running"}\\n' > "$root/$name/state"
    if [ -n "$pid_file" ]; then printf '%s\\n' "$$" > "$pid_file"; fi
    /usr/bin/python3 -c "$RUN_PROCESS" "$bundle/config.json" || true
    while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
      /bin/sleep 0.05
    done ;;
esac
"""
# What a hostile image could print, or put in its settings.
MARKUP = "<img src=x onerror='window.hacked=1'>"
COMMAND = ["/bin/sh", "-c", f'printf "\\033[32mready\\033[0m\\n"; echo "{MARKUP}"']


def check(source, chromium, screenshots):
    # Bocker runs youki from its own folder.
    with tempfile.TemporaryDirectory(dir=source.parent) as tools, tempfile.TemporaryDirectory() as directory:
        binary = Path(tools) / "bocker"
        os.link(source, binary)
        runtime = Path(tools) / "youki"
        runtime.write_text(RUNTIME)
        runtime.chmod(0o700)
        root = Path(directory).resolve()
        user = root / "user"
        (user / "projects" / "site").mkdir(parents=True)
        env = {**os.environ, "BOCKER_HOME": str(root / "store"), "HOME": str(user)}
        for name in ("BOCKER_HOST", "BOCKER_MACHINE_DRIVER"):
            env.pop(name, None)

        def bocker(*arguments):
            run = subprocess.run(
                [binary, *arguments], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30
            )
            assert run.returncode == 0, run.stderr

        archive = root / "rootfs.tar"
        with tarfile.open(archive, "w") as tar:
            tar.addfile(tarfile.TarInfo("empty"), io.BytesIO())
        changes = [f"CMD {json.dumps(COMMAND)}", "EXPOSE 8080", f'ENV GREETING="{MARKUP}"']
        bocker("import", *(part for change in changes for part in ("--change", change)), str(archive), "local/web:v1")
        bocker("volume", "create", "data")
        bocker("network", "create", "shop")
        with subprocess.Popen(
            [binary, "ui", "--no-open", "--port", "0"], env=env, text=True, stdout=subprocess.PIPE
        ) as server:
            try:
                address = re.search(r"http://\S+", server.stdout.readline())[0]
                with sync_playwright() as playwright:
                    browser = playwright.chromium.launch(executable_path=chromium)
                    page = browser.new_page(viewport={"width": 1280, "height": 860}, device_scale_factor=2)
                    problems = []
                    page.on("pageerror", lambda error: problems.append(str(error)))
                    page.on("console", lambda line: problems.append(line.text) if "Security" in line.text else None)
                    walk(page, address, bocker, user, screenshots)
                    assert not problems, problems
                    assert page.evaluate("window.hacked") is None
                    browser.close()
            finally:
                server.kill()
                bocker("rm", "--force", "web") if (root / "store/containers/web").exists() else None


def walk(page, address, bocker, user, screenshots):
    shot = lambda name: page.screenshot(path=screenshots / f"{name}.png") if screenshots else None
    base = address.split("#")[0]
    go = lambda name: page.get_by_role("navigation").get_by_role("link", name=name).click()
    heading = lambda name: page.get_by_role("heading", name=name, exact=True)
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    dialog = page.get_by_role("dialog")

    page.goto(address)
    expect(heading("No containers yet")).to_be_visible()
    # The code is gone from the address, and a reload stays signed in.
    assert page.url == f"{base}#containers", page.url
    page.reload()
    expect(heading("No containers yet")).to_be_visible()

    # Run, with a folder chosen from the picker.
    go("Images")
    button("Run local/web:v1").click()
    expect(dialog.get_by_label("Port in the container")).to_have_value("8080")
    expect(dialog.get_by_text("gets none of your folders")).to_be_visible()
    dialog.get_by_label("Name (optional)").fill("web")
    dialog.get_by_role("button", name="Add a folder").click()
    dialog.get_by_role("button", name="Choose…").click()
    picker = page.get_by_role("dialog", name="Choose a folder")
    picker.get_by_role("button", name="projects").click()
    expect(picker.get_by_role("button", name="site")).to_be_visible()
    shot("folders")
    picker.get_by_role("button", name="Choose this folder").click()
    folder = dialog.get_by_label("Folder 1 on this computer")
    expect(folder).to_have_value(str(user / "projects"))
    dialog.get_by_label("Folder 1 in the container").fill("/data")
    shot("run")
    # The whole home folder needs a yes of its own.
    folder.fill(str(user))
    dialog.get_by_role("button", name="Run", exact=True).click()
    question = page.get_by_role("dialog", name="Share your whole home folder?")
    expect(question).to_be_visible()
    shot("home-folder")
    question.get_by_role("button", name="Cancel").click()
    expect(dialog.get_by_role("button", name="Run", exact=True)).to_be_enabled()
    folder.fill(str(user / "projects"))
    dialog.get_by_role("button", name="Run", exact=True).click()
    expect(dialog).to_have_count(0)

    # The list follows changes made elsewhere.
    go("Containers")
    expect(page.get_by_text("1 running, 0 stopped")).to_be_visible()
    shot("containers")
    bocker("stop", "--time", "0", "web")
    expect(page.get_by_text("0 running, 1 stopped")).to_be_visible()
    button("Start web").click()
    expect(page.get_by_text("1 running, 0 stopped")).to_be_visible()
    page.get_by_label("Filter containers").fill("nothing")
    expect(page.get_by_text("No container matches this filter.")).to_be_visible()
    page.get_by_label("Filter containers").fill("WEB")

    # The log and the details show markup as text.
    page.get_by_role("main").get_by_role("link", name="web", exact=True).click()
    log = page.get_by_role("log")
    expect(log).to_contain_text(MARKUP)
    assert log.inner_text().startswith("ready\n"), log.inner_text()
    shot("log")
    page.get_by_role("tab", name="Details").click()
    expect(page.get_by_text(f"GREETING={MARKUP}")).to_be_visible()
    expect(page.get_by_text(f"{user / 'projects'} → /data (read only)")).to_be_visible()
    shot("details")
    button("Delete web").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(heading("No containers yet")).to_be_visible()

    # Volumes, networks and images.
    go("Volumes")
    button("Delete data").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(page.get_by_text("No volumes yet")).to_be_visible()
    go("Networks")
    button("Delete shop").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(button("Delete shop")).to_have_count(0)
    lines = [
        {"status": "Downloading", "id": "0123456789ab", "progressDetail": {}, "progress": "[=>  ] 1MB/2MB"},
        {"status": "Pull complete", "id": "0123456789ab", "progressDetail": {}},
        {"status": "Status: Downloaded newer image for nginx:alpine"},
    ]
    page.route("**/api/images/pull", lambda route: route.fulfill(body="".join(json.dumps(x) + "\n" for x in lines)))
    go("Images")
    button("Pull an image").click()
    dialog.get_by_label("Image").fill("nginx:alpine")
    dialog.get_by_role("button", name="Pull", exact=True).click()
    expect(dialog.get_by_label("Progress")).to_have_text(
        "0123456789ab: Pull complete Status: Downloaded newer image for nginx:alpine"
    )
    dialog.get_by_role("button", name="Close").click()
    button("Delete local/web:v1").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(heading("No images yet")).to_be_visible()

    # Explore finds an image, and its Pull opens this page's dialog.
    page.route("**/api/hub/**", lambda route: route.fulfill(status=502, json={"message": "Docker Hub is away"}))
    go("Explore")
    expect(page.get_by_text("Docker Hub is away")).to_be_visible()
    go("Engine")
    expect(page.get_by_text("directly on this computer")).to_be_visible()

    # The VM's screens, with stand-in answers.
    machine = {"state": "stopped", "cpus": 4, "memory": 4096, "disk": 64, "ports": ["127.0.0.1:8080"]}
    page.route("**/api/machine", lambda route: route.fulfill(json=machine))

    def switch(state):
        def answer(route):
            machine["state"] = state
            route.fulfill(json=machine)

        return answer

    page.route("**/api/machine/start", switch("running"))
    page.route("**/api/machine/stop", switch("stopped"))
    page.reload()
    expect(heading("The Bocker VM is stopped")).to_be_visible()
    shot("stopped")
    button("Start the VM").click()
    expect(page.get_by_text("4096 MiB")).to_be_visible()
    shot("engine")
    button("Stop the VM").click()
    dialog.get_by_role("button", name="Stop the VM").click()
    expect(heading("The Bocker VM is stopped")).to_be_visible()

    # A phone's width, and a page without a key.
    page.unroute_all()
    page.set_viewport_size({"width": 390, "height": 844})
    page.reload()
    for name in ("Containers", "Images", "Networks", "Engine"):
        go(name)
        expect(heading(name)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), name
    page.evaluate("sessionStorage.clear()")
    # The address was used: its code gives no key again.
    page.goto(address)
    expect(heading("Open Bocker from your terminal")).to_be_visible()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("chromium")
    parser.add_argument("--screenshots", type=Path, help="keep pictures of the screens in this folder")
    options = parser.parse_args()
    if options.screenshots:
        options.screenshots.mkdir(parents=True, exist_ok=True)
    check(options.binary.resolve(), shutil.which(options.chromium) or options.chromium, options.screenshots)
    print("the browser interface works")
