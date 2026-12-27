"""Vérifie qu'une ancienne version installée passe seule à la dernière version publiée.

usage : emulator_update_test.py <ancien apk> <dossier de sortie>
"""
import re, subprocess, sys, time
from pathlib import Path

apk, out = sys.argv[1], Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
PKG = "io.github.mathisadvcpu.mirotel"


def sh(cmd):
    return subprocess.run(["adb", "shell", cmd], capture_output=True, text=True, timeout=120).stdout


def shot(name):
    with open(out / f"{name}.png", "wb") as f:
        subprocess.run(["adb", "exec-out", "screencap", "-p"], stdout=f, timeout=60)


def version():
    m = re.search(r"versionName=(\S+)", sh(f"dumpsys package {PKG}"))
    return m and m.group(1)


try:
    sh("settings put global hide_error_dialogs 1")
    subprocess.run(["adb", "install", "-r", apk], check=True)
    assert version() == "0.0.1", version()
    sh(f"appops set {PKG} REQUEST_INSTALL_PACKAGES allow")
    time.sleep(10)  # laisser le réseau de l'émulateur se stabiliser
    sh(f"am start -W -n {PKG}/.MainActivity")
    asked, last = False, ""
    for i in range(45):
        time.sleep(2)
        if version() != "0.0.1":
            print(f"mise à jour vers {version()} ; confirmation demandée : {asked}")
            break
        sh("uiautomator dump /sdcard/ui.xml")
        ui = sh("cat /sdcard/ui.xml")
        m = re.search(r'resource-id="[^"]*update_status"', ui) and re.search(r'text="([^"]*)" resource-id="[^"]*update_status"', ui)
        if m and m.group(1) != last:
            last = m.group(1)
            print("app :", last, flush=True)
        # Le réseau de l'émulateur met parfois du temps à répondre.
        if "Échec" in last:
            b = re.search(r'resource-id="[^"]*update_button"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', ui)
            if b:
                x0, y0, x1, y1 = map(int, b.groups())
                sh(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
        b = re.search(r'text="(?:Install|Update|INSTALL|UPDATE)"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', ui)
        if b and "packageinstaller" in ui:
            shot("confirmation")
            asked = True
            x0, y0, x1, y1 = map(int, b.groups())
            sh(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
    else:
        raise AssertionError(f"toujours en 0.0.1 ; dernier message : {last}")
    sh(f"am start -W -n {PKG}/.MainActivity")
    time.sleep(3)
    shot("apres")
    print("TOUT EST BON")
finally:
    shot("dernier")
    (out / "logcat.txt").write_text(subprocess.run(["adb", "logcat", "-d"], capture_output=True, text=True).stdout)
