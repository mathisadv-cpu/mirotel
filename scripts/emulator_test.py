"""Test complet sur émulateur : l'app Android projette vers un récepteur Rust.

usage : emulator_test.py <apk> <programme recv> <dossier de sortie>
"""
import re, subprocess, sys, threading, time, xml.etree.ElementTree as ET
from pathlib import Path

apk, recv, out = sys.argv[1], sys.argv[2], Path(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)
PKG = "io.github.mathisadvcpu.mirotel"


def adb(*args, check=True):
    r = subprocess.run(["adb", *args], capture_output=True, text=True, timeout=120)
    if check and r.returncode:
        raise RuntimeError(f"adb {args}: {r.stdout}{r.stderr}")
    return r.stdout


def sh(cmd, check=True):
    return adb("shell", cmd, check=check)


def shot(name):
    with open(out / f"{name}.png", "wb") as f:
        subprocess.run(["adb", "exec-out", "screencap", "-p"], stdout=f, timeout=60)


def nodes():
    sh("uiautomator dump /sdcard/ui.xml", check=False)
    text = sh("cat /sdcard/ui.xml", check=False)
    try:
        return list(ET.fromstring(text[text.index("<?xml"):]).iter("node"))
    except (ValueError, ET.ParseError):
        return []


def find(rid=None, text=None):
    for n in nodes():
        if rid and n.get("resource-id") == f"{PKG}:id/{rid}":
            return n
        if text and re.fullmatch(text, n.get("text", ""), re.I):
            return n


def tap(node):
    a, b, c, d = map(int, re.findall(r"\d+", node.get("bounds")))
    sh(f"input tap {(a + c) // 2} {(b + d) // 2}")


def wait(what, test, seconds=40):
    end = time.time() + seconds
    while time.time() < end:
        r = test()
        # Un élément XML sans enfant vaut « faux » en Python.
        if r is not None and r is not False:
            print(f"OK  {what}", flush=True)
            return r
        time.sleep(0.5)
    raise AssertionError(f"ÉCHEC : {what}")


def fill(rid, text):
    tap(wait(f"champ {rid}", lambda: find(rid)))
    time.sleep(0.5)
    sh("input keyevent KEYCODE_MOVE_END " + "KEYCODE_DEL " * 16)
    sh(f"input text {text}")
    if "mInputShown=true" in sh("dumpsys input_method"):
        sh("input keyevent KEYCODE_BACK")
    time.sleep(1)


log = []
server = subprocess.Popen([recv, "246810", str(out / "flux"), "720", "30", "4000"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)


def pump():
    for line in server.stdout:
        log.append(line.strip())
        print("  PC>", line.strip(), flush=True)


threading.Thread(target=pump, daemon=True).start()


def videos():
    return [tuple(map(int, l.split()[1].split("x"))) for l in log if l.startswith("VIDEO")]


def order(text):
    server.stdin.write(text + "\n")
    server.stdin.flush()


try:
    api = int(sh("getprop ro.build.version.sdk"))
    print("API", api)
    # Les plantages du lanceur de l'émulateur ne doivent pas masquer notre écran.
    sh("settings put global hide_error_dialogs 1")
    sh("settings put system accelerometer_rotation 0; settings put system user_rotation 0")
    # Comme en vrai : le téléphone est déjà en Wi-Fi quand on ouvre l'application.
    wait("Wi-Fi connecté", lambda: "inet " in sh("ip -4 addr show wlan0", check=False), 90)
    time.sleep(3)
    adb("install", "-r", apk)
    sh(f"appops set {PKG} PROJECT_MEDIA allow", check=False)
    if api >= 33:
        sh(f"pm grant {PKG} android.permission.POST_NOTIFICATIONS", check=False)
    sh(f"am start -W -n {PKG}/.MainActivity")
    wait("écran d'accueil", lambda: find("code"))
    shot("1-accueil")

    fill("address", "10.0.2.2")
    fill("code", "111111")
    tap(wait("bouton", lambda: find("connect")))
    wait("mauvais code refusé", lambda: find("message", None) is not None and "incorrect" in find("message").get("text", ""))
    shot("2-mauvais-code")
    assert not any(l.startswith("CONNECTE") for l in log)

    fill("code", "246810")
    tap(find("connect"))
    wait("téléphone authentifié", lambda: any(l.startswith("CONNECTE") for l in log))

    def consent_or_video():
        if videos():
            return True
        for label in ("Start now", "Start recording or casting.*", "Start", "Share screen", "Next"):
            n = find(text=label)
            if n is not None:
                tap(n)
                break

    wait("projection démarrée", consent_or_video)
    w, h = videos()[-1]
    assert w < h and w == 720, (w, h)
    wait("images reçues", lambda: any(l.startswith("IMAGES") for l in log))
    wait("écran de projection", lambda: find("stop"))
    shot("3-projection")

    # Du mouvement, hors de l'application.
    sh("am start -a android.settings.SETTINGS")
    for _ in range(4):
        sh("input swipe 300 900 300 300 300")
        sh("input swipe 300 300 300 900 300")
    n = len(videos())
    order("480 60 2000")
    wait("résolution changée depuis le PC", lambda: len(videos()) > n and min(videos()[-1]) == 480)
    time.sleep(2)

    # Rester connecté sans rien afficher de nouveau pendant plus de 15 s.
    time.sleep(18)
    assert not any(l.startswith("DECONNECTE") for l in log), "liaison perdue au repos"

    n = len(videos())
    sh(f"am start -W -n {PKG}/.MainActivity")
    sh("settings put system user_rotation 1")
    time.sleep(5)
    if len(videos()) == n:
        print(sh("dumpsys input | grep -i orientation; settings get system user_rotation", check=False))
        sh("settings put system accelerometer_rotation 1")
        adb("emu", "rotate")
    wait("rotation suivie", lambda: len(videos()) > n and videos()[-1][0] > videos()[-1][1])
    time.sleep(3)
    sh("settings put system accelerometer_rotation 0; settings put system user_rotation 0")
    time.sleep(3)

    sh(f"am start -W -n {PKG}/.MainActivity")
    tap(wait("bouton Arrêter", lambda: find("stop")))
    wait("PC prévenu de la fin", lambda: any(l.startswith("DECONNECTE") for l in log))
    wait("retour à l'accueil", lambda: find("connect"))
    shot("4-fin")

    crashes = adb("logcat", "-d", "-b", "crash")
    assert PKG not in crashes, crashes
    for f in sorted(out.glob("flux-*.h264")):
        r = subprocess.run(["ffmpeg", "-v", "error", "-i", str(f), "-f", "null", "-"], capture_output=True, text=True)
        c = subprocess.run(["ffprobe", "-v", "error", "-count_frames", "-show_entries", "stream=nb_read_frames,width,height",
                            "-of", "csv=p=0", str(f)], capture_output=True, text=True)
        print(f.name, f.stat().st_size, "octets", c.stdout.strip(), r.stderr[:300])
        assert not r.stderr, "flux vidéo abîmé"
    print("TOUT EST BON")
finally:
    shot("dernier")
    (out / "logcat.txt").write_text(adb("logcat", "-d", check=False), encoding="utf-8")
    server.kill()
