"""Portable pilot (Windows & Linux x64). The bundled Rust process owns the printer connection."""
from ipaddress import IPv4Address, ip_network
from pathlib import Path
from queue import Queue
from threading import Event, Thread
import importlib.util
import json
import os
import shutil
import socket
import struct
import subprocess
import sys
import time

READER = Path(__file__).with_name("Reader.exe" if sys.platform == "win32" else "Reader")
PRIVATE = [ip_network(x) for x in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")]

MEDIA = [
    ("0", "A4 (210 × 297 mm)"),
    ("1", "A5 (148 × 210 mm)"),
    ("2", "Lettre US (8,5 × 11\")"),
    ("3", "A6 (105 × 148 mm)"),
    ("4", "A3 (297 × 420 mm)"),
    ("5", "Légal US (8,5 × 14\")"),
    ("6", "Executive (7,25 × 10,5\")"),
    ("7", "B5 JIS (182 × 257 mm)"),
    ("8", "Photo 10 × 15 cm"),
    ("9", "Photo 13 × 18 cm"),
    ("10", "Photo 20 × 25 cm"),
    ("11", "Hagaki (100 × 148 mm)"),
    ("12", "Enveloppe DL"),
    ("13", "Enveloppe C6"),
    ("14", "Enveloppe N°10"),
]
QUALITIES = [("4", "Normale"), ("3", "Brouillon"), ("5", "Haute")]
WARNINGS = {
    "media-empty": "Bac vide",
    "media-low": "Peu de papier",
    "media-needed": "Ajoutez du papier",
    "media-jam": "Bourrage papier",
    "door-open": "Porte ouverte",
    "cover-open": "Capot ouvert",
    "marker-supply-empty": "Cartouche vide",
    "marker-supply-low": "Encre faible",
    "paused": "En pause",
    "input-tray-missing": "Bac absent",
}


def is_private_v4(text, allow_loopback=False, port=631):
    try:
        ip = IPv4Address(text.strip())
    except ValueError:
        return None
    if any(ip in net for net in PRIVATE):
        return ip
    if allow_loopback and ip.is_loopback and port >= 1024:
        return ip
    return None


def address(text, allow_loopback=False, port=631):
    ip = is_private_v4(text, allow_loopback=allow_loopback, port=port)
    if ip is None:
        raise ValueError
    return ip


def pack_mode(gray=False, media=0, quality=4, printing=True):
    g = 1 if gray else 0
    if not printing:
        return g
    if not (0 <= media < len(MEDIA)) or quality not in (0, 3, 4, 5):
        raise ValueError
    return g | ((media & 15) << 1) | (quality << 5)


def build_header(ip, mode, dpi, size):
    return ip.packed + struct.pack(">BHI", mode, dpi, size)


def validate_jpeg(path):
    p = Path(path)
    if p.stat().st_size > 16 * 1024 * 1024:
        raise OSError
    data = p.read_bytes()
    if not data.startswith(b"\xff\xd8") or not data.endswith(b"\xff\xd9"):
        raise OSError
    return data


def validate_document(path):
    p = Path(path)
    size = p.stat().st_size
    if size == 0 or size > 24 * 1024 * 1024:
        raise OSError
    data = p.read_bytes()
    if data.startswith(b"%PDF-"):
        return "pdf", data
    if size <= 16 * 1024 * 1024 and data.startswith(b"\xff\xd8") and data.endswith(b"\xff\xd9"):
        return "jpeg", data
    if p.suffix.lower() in (".png", ".bmp", ".webp"):
        return "image", data
    raise OSError


def encode_plr0_from_image(path, gray=False, dpi=200):
    try:
        from PIL import Image, ImageOps
    except ImportError:
        return None
    with Image.open(path) as im:
        im = ImageOps.exif_transpose(im)
        target_w = int(round(2480 * dpi / 300.0))
        target_h = int(round(3508 * dpi / 300.0))
        im.thumbnail((target_w - 80, target_h - 80), Image.Resampling.LANCZOS)
        bg = Image.new("L" if gray else "RGB", (target_w, target_h), 255 if gray else (255, 255, 255))
        conv = im.convert("L" if gray else "RGB")
        bg.paste(conv, ((target_w - conv.width) // 2, (target_h - conv.height) // 2))
        raw = bg.tobytes()
        return b"PLR0" + struct.pack(">IIHB", bg.width, bg.height, dpi, 1 if gray else 0) + raw


def _clean_path(raw, default):
    if not raw:
        return default
    s = raw.strip()
    if not s or ".." in s or "?" in s or any(ord(c) <= 32 or ord(c) >= 127 for c in s):
        return default
    return s if s.startswith("/") else "/" + s


def clean_uuid(text):
    """Forme canonique d'un UUID (IPP printer-uuid, clé Bonjour UUID), None si invalide. Même règle que probe.rs."""
    s = (text or "").strip().lower()
    if s.startswith("urn:uuid:"):
        s = s[9:]
    digits = s.replace("-", "")
    if not s or len(s) > 36 or len(digits) != 32 or any(c not in "0123456789abcdef" for c in digits):
        return None
    return s


def pick_endpoint(eps, chosen_uuid=None, chosen_name=None):
    """Rang de l'imprimante à garder après une nouvelle recherche : même UUID, sinon même nom, sinon la première."""
    if chosen_uuid:
        for i, ep in enumerate(eps):
            if ep.get("uuid") == chosen_uuid:
                return i
    if chosen_name:
        for i, ep in enumerate(eps):
            if ep.get("name") == chosen_name:
                return i
    return 0


def parse_dashboard(raw):
    parts = raw.strip().split("|")
    if len(parts) != 6 or parts[0] != "ok":
        raise ValueError
    printing = [item for item in parts[1].split(",") if item]
    scan = [item for item in parts[2].split(",") if item]
    raw_model = next((x[6:] for x in printing if x.startswith("model=")), None)
    model = raw_model or "Imprimante locale"
    fw = next((x[3:] for x in printing if x.startswith("fw=")), "—")
    queue = next((x.split("=", 1)[1] for x in printing if x.startswith("queued-job-count=")), "—")
    alerts = [WARNINGS[x[6:]] for x in printing if x.startswith("alert=") and x[6:] in WARNINGS]
    media = sorted(
        {int(x[6:]) for x in printing if x.startswith("media=") and x[6:].isdigit() and 0 <= int(x[6:]) < len(MEDIA)}
    )
    qualities = [
        int(x[24:])
        for x in printing
        if x.startswith("print-quality-supported=") and x[24:].isdigit() and int(x[24:]) in (3, 4, 5)
    ]
    supplies = []
    for item in printing:
        if not item.startswith("supply="):
            continue
        fields = item[7:].split(":", 4)
        if len(fields) == 5:
            _, pct, color, kind, name = fields
            supplies.append({"pct": pct, "color": color, "kind": kind, "name": name or "Cartouche"})
    xs = {int(x[2:]) for x in scan if x.startswith("x=") and x[2:].isdigit()}
    ys = {int(x[2:]) for x in scan if x.startswith("y=") and x[2:].isdigit()}
    dpis = sorted(d for d in (xs & ys) if d in (75, 100, 150, 200, 300, 600))
    scan_sources = []
    if "input=platen" in scan or not any(x.startswith("input=") for x in scan):
        scan_sources.append(("platen", "Vitre"))
    if "input=adf" in scan or "input=adf-duplex" in scan:
        scan_sources.append(("adf", "Chargeur (ADF)"))
    if "input=adf-duplex" in scan:
        scan_sources.append(("adf-duplex", "Chargeur recto-verso"))
    # Identifiant gardé en mémoire pour la session, jamais affiché ni écrit.
    uuid = next((clean_uuid(x[5:]) for x in printing if x.startswith("uuid=")), None)
    has_color_caps = any(
        x in printing for x in ("v=color", "v=monochrome", "v=auto", "v=auto-monochrome")
    )
    return {
        "raw_model": raw_model,
        "uuid": uuid,
        "model": model,
        "fw": fw,
        "k": parts[3] or "—",
        "c": parts[4] or "—",
        "supplies": supplies,
        "ip": parts[5],
        "queue": queue,
        "alerts": alerts,
        "align": "align" in printing,
        "print_jpeg": "v=image/jpeg" in printing,
        "print_pdf": "v=application/pdf" in printing,
        "print_raster": "v=image/pwg-raster" in printing or "v=image/urf" in printing,
        "print_auto_duplex": "v=two-sided-long-edge" in printing,
        "print_color": (not has_color_caps) or "v=color" in printing or "v=auto" in printing,
        "print_gray": (not has_color_caps) or "v=monochrome" in printing or "v=auto-monochrome" in printing,
        "media": media or [0],
        "qualities": sorted(set(qualities)) or [4],
        "scan_jpeg": "v=image/jpeg" in scan,
        "scan_color": "v=rgb24" in scan,
        "scan_gray": "v=grayscale8" in scan,
        "scan_dpi": dpis,
        "scan_sources": scan_sources or [("platen", "Vitre")],
    }


def merge_light(raw, full_raw):
    """Lecture allégée : reprend les capacités du scanner et le calibrage de la dernière lecture complète."""
    parts, full = raw.strip().split("|"), (full_raw or "").strip().split("|")
    if len(parts) != 6 or len(full) != 6:
        return raw
    parts[2] = full[2]
    printing = [x for x in parts[1].split(",") if x]
    if "align" in full[1].split(",") and "align" not in printing:
        printing.append("align")
    parts[1] = ",".join(printing)
    return "|".join(parts)


def local_address():
    """Adresse IPv4 locale de sortie. Un connect UDP n'envoie aucun paquet."""
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("224.0.0.251", 5353))
            return s.getsockname()[0]
    except OSError:
        return None


REFRESH_PERIOD = 300


def next_delay(online, failures, focused):
    """Secondes avant la prochaine lecture automatique, None pour aucune (même règle que sur Mac).

    Lecture à l'ouverture, après chaque impression, sur Actualiser ou au changement de réseau, et au plus
    toutes les 5 minutes : une imprimante en réseau peut servir à d'autres postes. Seule exception : une
    nouvelle tentative 3 s après un premier échec, avant de déclarer l'imprimante perdue."""
    if not focused:
        return None
    if online and failures == 1:
        return 3
    return REFRESH_PERIOD


def _dns_name(buf, offset):
    labels, end = [], None
    for _ in range(64):
        if offset >= len(buf):
            raise ValueError
        n = buf[offset]
        offset += 1
        if n == 0:
            return ".".join(labels), offset if end is None else end
        if n >= 192:
            if offset >= len(buf):
                raise ValueError
            ptr = ((n & 63) << 8) | buf[offset]
            if end is None:
                end = offset + 1
            offset = ptr
        elif n <= 63:
            if offset + n > len(buf):
                raise ValueError
            labels.append(buf[offset : offset + n].decode("utf-8", "replace"))
            offset += n
        else:
            raise ValueError
    raise ValueError


def parse_txt(rdata):
    kv = {}
    i = 0
    while i < len(rdata):
        n = rdata[i]
        i += 1
        if i + n > len(rdata):
            break
        entry = rdata[i : i + n].decode("utf-8", "replace")
        i += n
        if "=" in entry:
            k, v = entry.split("=", 1)
            kv[k.strip().lower()] = v.strip()
    return kv


def parse_mdns_endpoints(buf):
    if len(buf) < 12:
        return []
    _, _, qd, an, ns, ar = struct.unpack_from(">HHHHHH", buf, 0)
    pos = 12
    for _ in range(qd):
        _, pos = _dns_name(buf, pos)
        pos += 4
    ipp_ptrs, scan_ptrs, srvs, txts, addrs = [], [], {}, {}, {}
    for _ in range(an + ns + ar):
        if pos >= len(buf):
            break
        owner, pos = _dns_name(buf, pos)
        if pos + 10 > len(buf):
            break
        rtype, _, _, rdlen = struct.unpack_from(">HHIH", buf, pos)
        pos += 10
        end = pos + rdlen
        if end > len(buf):
            break
        low = owner.lower()
        if rtype == 12:
            target, _ = _dns_name(buf, pos)
            if low.endswith("_ipp._tcp.local"):
                ipp_ptrs.append(target)
            elif low.endswith("_uscan._tcp.local"):
                scan_ptrs.append(target)
        elif rtype == 33 and rdlen >= 6:
            _, _, port = struct.unpack_from(">HHH", buf, pos)
            host, _ = _dns_name(buf, pos + 6)
            srvs[low] = (port, host.lower())
        elif rtype == 16:
            txts[low] = parse_txt(buf[pos:end])
        elif rtype == 1 and rdlen == 4:
            ip = ".".join(str(b) for b in buf[pos:end])
            if is_private_v4(ip, allow_loopback=True, port=60000):
                addrs[low] = ip
        pos = end

    scans_by_ip = {}
    for svc in scan_ptrs:
        port, host = srvs.get(svc.lower(), (0, ""))
        ip = addrs.get(host)
        if port > 0 and ip and is_private_v4(ip, allow_loopback=True, port=port):
            txt = txts.get(svc.lower(), {})
            scans_by_ip[ip] = (port, _clean_path(txt.get("rs"), "/eSCL"))

    found = []
    seen = set()
    for svc in ipp_ptrs:
        port, host = srvs.get(svc.lower(), (0, ""))
        ip = addrs.get(host)
        if port <= 0 or not ip or not is_private_v4(ip, allow_loopback=True, port=port):
            continue
        key = (ip, port)
        if key in seen:
            continue
        seen.add(key)
        txt = txts.get(svc.lower(), {})
        label = svc.split("._ipp.", 1)[0]
        scan_port, scan_path = scans_by_ip.get(ip, (80, "/eSCL"))
        found.append(
            {
                "name": label,
                "ip": ip,
                "port": port,
                "rp": _clean_path(txt.get("rp"), "/ipp/print"),
                "scan_port": scan_port,
                "scan_path": scan_path,
                "usb": ip.startswith("127."),
                "uuid": clean_uuid(txt.get("uuid")),
            }
        )
    return found


def parse_mdns(buf):
    return [(item["name"], item["ip"]) for item in parse_mdns_endpoints(buf)]


def _mdns_query(service_labels):
    parts = [struct.pack(">HHHHHH", 0, 0, len(service_labels), 0, 0, 0)]
    for svc in service_labels:
        for lbl in svc.split("."):
            b = lbl.encode()
            parts.append(bytes([len(b)]) + b)
        parts.append(b"\x00\x00\x0c\x00\x01")
    return b"".join(parts)


def discover_local_usb():
    items = []
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    if sys.platform.startswith("linux") and shutil.which("avahi-browse"):
        try:
            res = subprocess.run(
                ["avahi-browse", "-rtp", "_ipp._tcp"],
                capture_output=True,
                text=True,
                timeout=1.8,
                creationflags=flags,
            )
            for line in res.stdout.splitlines():
                cols = line.split(";")
                if cols and cols[0] == "=" and len(cols) >= 9:
                    ip = cols[7].strip()
                    port = int(cols[8]) if cols[8].isdigit() else 0
                    if ip.startswith("127.") and port >= 1024:
                        rp = "/ipp/print"
                        for tok in cols[9:]:
                            tok = tok.strip().strip('"')
                            if tok.lower().startswith("rp="):
                                rp = _clean_path(tok[3:], "/ipp/print")
                        items.append(
                            {
                                "name": f"{cols[3]} [USB]",
                                "ip": ip,
                                "port": port,
                                "rp": rp,
                                "scan_port": port,
                                "scan_path": "/eSCL",
                                "usb": True,
                            }
                        )
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
    elif sys.platform == "win32" and shutil.which("powershell"):
        try:
            res = subprocess.run(
                [
                    "powershell",
                    "-NoProfile",
                    "-Command",
                    "Get-Printer | Where-Object {$_.PortName -like 'USB*' -or $_.PortName -like 'IPP*'} | Select-Object Name,PortName | ConvertTo-Json -Compress",
                ],
                capture_output=True,
                text=True,
                timeout=2.5,
                creationflags=flags,
            )
            if res.returncode == 0 and res.stdout.strip():
                parsed = json.loads(res.stdout)
                if isinstance(parsed, dict):
                    parsed = [parsed]
                for row in parsed:
                    port_name = str(row.get("PortName", ""))
                    if port_name.startswith("http://") or port_name.startswith("https://"):
                        continue
                    items.append({"hint": f"{row.get('Name', 'Imprimante')} ({port_name})"})
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
    return items


def discover_printers(timeout=1.4):
    query = _mdns_query(["_ipp._tcp.local", "_uscan._tcp.local"])
    merged = {}
    hints = []
    try:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
        sock.settimeout(0.25)
        sock.sendto(query, ("224.0.0.251", 5353))
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                data, _ = sock.recvfrom(4096)
            except socket.timeout:
                continue
            for ep in parse_mdns_endpoints(data):
                key = (ep["ip"], ep["port"])
                prev = merged.get(key)
                if not prev:
                    merged[key] = ep
                else:
                    if prev["rp"] == "/ipp/print" and ep["rp"] != "/ipp/print":
                        prev["rp"] = ep["rp"]
                    if not prev.get("uuid") and ep.get("uuid"):
                        prev["uuid"] = ep["uuid"]
                    if prev["scan_path"] == "/eSCL" and ep["scan_path"] != "/eSCL":
                        prev["scan_path"] = ep["scan_path"]
                        prev["scan_port"] = ep["scan_port"]
    except OSError:
        pass
    finally:
        try:
            sock.close()
        except Exception:
            pass
    for item in discover_local_usb():
        if "hint" in item:
            hints.append(item["hint"])
        else:
            merged.setdefault((item["ip"], item["port"]), item)
    return list(merged.values()), hints


def call_reader(
    ip,
    job,
    mode=0,
    dpi=300,
    data=b"",
    model=None,
    cancel_event=None,
    proc_box=None,
    ipp_port=631,
    ipp_path="/ipp/print",
    escl_port=80,
    escl_path="/eSCL",
    sides="one-sided",
    scan_source="platen",
    allow_loopback=False,
    light=False,
    full_raw=None,
):
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    env = dict(os.environ)
    env["PRINTLOCAL_IPP_PORT"] = str(ipp_port)
    env["PRINTLOCAL_IPP_PATH"] = ipp_path
    env["PRINTLOCAL_ESCL_PORT"] = str(escl_port)
    env["PRINTLOCAL_ESCL_PATH"] = escl_path
    env["PRINTLOCAL_SIDES"] = sides
    env["PRINTLOCAL_SCAN_SOURCE"] = scan_source
    if allow_loopback:
        env["PRINTLOCAL_ALLOW_LOOPBACK"] = "1"
    if model:
        env["PRINTLOCAL_MODEL"] = model

    if job == "status":
        if light:
            env["PRINTLOCAL_LIGHT"] = "1"
        args = [str(READER), "dashboard", str(ip)] + ([model] if model else [])
        result = subprocess.run(args, capture_output=True, timeout=25, check=True, env=env, creationflags=flags)
        raw = result.stdout.decode()
        caps = parse_dashboard(merge_light(raw, full_raw) if light else raw)
        caps["full_raw"] = None if light else raw.strip()
        return caps
    if job not in ("print", "scan"):
        raise ValueError
    header = build_header(ip, mode, dpi, len(data))
    with subprocess.Popen(
        [str(READER), job], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, creationflags=flags
    ) as p:
        if proc_box is not None:
            proc_box["proc"] = p
        try:
            p.stdin.write(header + data)
            p.stdin.flush()
            if cancel_event and cancel_event.is_set():
                try:
                    p.stdin.write(b"x")
                    p.stdin.flush()
                except OSError:
                    pass
            result = p.stdout.read(48 * 1024 * 1024 + 1)
            code = p.wait()
        finally:
            if proc_box is not None:
                proc_box["proc"] = None
    if code == 12:
        raise InterruptedError
    if code != 0:
        raise OSError
    if job == "print":
        return "Impression terminée."
    if not result.startswith(b"\xff\xd8") or not result.endswith(b"\xff\xd9"):
        raise OSError
    return result


def main():
    import tkinter as tk
    from tkinter import ttk, filedialog, messagebox

    root = tk.Tk()
    root.title("PrintLocal")
    root.minsize(580, 520)
    box = ttk.Frame(root, padding=20)
    box.pack(fill="both", expand=True)

    top = ttk.Frame(box)
    top.pack(fill="x")
    ttk.Label(top, text="Imprimante réseau (mDNS / IPP) ou adresse IPv4 privée").pack(anchor="w")
    row = ttk.Frame(top)
    row.pack(fill="x", pady=(4, 8))
    host_var = tk.StringVar()
    host = ttk.Combobox(row, textvariable=host_var, width=32)
    host.pack(side="left", fill="x", expand=True)
    discover_btn = ttk.Button(row, text="Rechercher")
    discover_btn.pack(side="left", padx=(6, 0))
    check_btn = ttk.Button(row, text="Actualiser")
    check_btn.pack(side="left", padx=(6, 0))

    summary_var = tk.StringVar(value="Aucune imprimante vérifiée.")
    ttk.Label(box, textvariable=summary_var).pack(anchor="w", pady=(0, 10))

    tabs = ttk.Notebook(box)
    tabs.pack(fill="both", expand=True)
    p_tab = ttk.Frame(tabs, padding=14)
    s_tab = ttk.Frame(tabs, padding=14)
    i_tab = ttk.Frame(tabs, padding=14)
    tabs.add(p_tab, text="Impression")
    tabs.add(s_tab, text="Numérisation")
    tabs.add(i_tab, text="Informations")

    # Impression tab
    file_path = None
    file_kind = None
    file_var = tk.StringVar(value="Aucun document sélectionné (JPEG ou PDF).")
    ttk.Label(p_tab, textvariable=file_var).pack(anchor="w", pady=(0, 8))
    choose_btn = ttk.Button(p_tab, text="Choisir un JPEG ou PDF…")
    choose_btn.pack(anchor="w", pady=(0, 10))

    p_mode = tk.StringVar(value="Couleur")
    p_media = tk.StringVar(value=MEDIA[0][1])
    p_qual = tk.StringVar(value="Normale")
    p_sides = tk.StringVar(value="Recto")
    p_copies = tk.IntVar(value=1)
    p_sides_box = ttk.Combobox(p_tab, textvariable=p_sides, values=["Recto"], state="readonly")
    for lbl, widget in (
        ("Mode", ttk.Combobox(p_tab, textvariable=p_mode, values=["Couleur", "Noir et blanc"], state="readonly")),
        ("Format", ttk.Combobox(p_tab, textvariable=p_media, values=[m[1] for m in MEDIA], state="readonly")),
        ("Qualité", ttk.Combobox(p_tab, textvariable=p_qual, values=[q[1] for q in QUALITIES], state="readonly")),
        ("Faces", p_sides_box),
    ):
        r = ttk.Frame(p_tab)
        r.pack(fill="x", pady=3)
        ttk.Label(r, text=lbl, width=14).pack(side="left")
        widget.pack(side="left", fill="x", expand=True)
    r_cp = ttk.Frame(p_tab)
    r_cp.pack(fill="x", pady=3)
    ttk.Label(r_cp, text="Exemplaires", width=14).pack(side="left")
    ttk.Spinbox(r_cp, from_=1, to=10, textvariable=p_copies, width=6).pack(side="left")
    print_btn = ttk.Button(p_tab, text="Imprimer", state="disabled")
    print_btn.pack(fill="x", pady=(14, 0))

    # Numérisation tab
    s_source = tk.StringVar(value="Vitre")
    s_mode = tk.StringVar(value="Couleur")
    s_dpi = tk.StringVar(value="300")
    s_source_box = ttk.Combobox(s_tab, textvariable=s_source, values=["Vitre"], state="readonly")
    s_mode_box = ttk.Combobox(s_tab, textvariable=s_mode, values=["Couleur", "Niveaux de gris"], state="readonly")
    s_dpi_box = ttk.Combobox(s_tab, textvariable=s_dpi, values=["75", "100", "150", "200", "300", "600"], state="readonly")
    for lbl, widget in (("Source", s_source_box), ("Mode", s_mode_box), ("Résolution (ppp)", s_dpi_box)):
        r = ttk.Frame(s_tab)
        r.pack(fill="x", pady=4)
        ttk.Label(r, text=lbl, width=18).pack(side="left")
        widget.pack(side="left", fill="x", expand=True)
    scan_btn = ttk.Button(s_tab, text="Numériser", state="disabled")
    scan_btn.pack(fill="x", pady=(16, 0))

    # Informations tab
    info_var = tk.StringVar(value="Vérifiez une imprimante pour afficher ses informations.")
    ttk.Label(i_tab, textvariable=info_var, justify="left").pack(anchor="w")

    footer = ttk.Frame(box)
    footer.pack(fill="x", pady=(10, 0))
    status = tk.StringVar()
    ttk.Label(footer, textvariable=status).pack(side="left")
    cancel_btn = ttk.Button(footer, text="Annuler", state="disabled")
    cancel_btn.pack(side="right")

    replies = Queue()
    state = {"ip": None, "ep": None, "caps": None, "busy": False, "polling": False, "discovered": {}, "hints": [], "chosen_uuid": None, "chosen_name": None,
             # Actualisation : même règle que sur Mac (cadence, nouvelle tentative, lectures allégées).
             "online": False, "failures": 0, "due": None, "last_read": 0.0,
             "full_raw": None, "full_at": 0.0, "full_ip": None,
             "network": local_address(), "network_checked": time.monotonic()}
    cancel_ev = Event()
    proc_box = {"proc": None}

    def can_print(caps):
        if not caps or not file_path:
            return False
        if file_kind == "pdf":
            return caps["print_pdf"]
        if file_kind == "jpeg":
            return caps["print_jpeg"] or caps["print_pdf"] or (caps["print_raster"] and importlib.util.find_spec("PIL") is not None)
        if file_kind == "image":
            return caps["print_raster"] and importlib.util.find_spec("PIL") is not None
        return False

    def set_busy(flag):
        state["busy"] = flag
        st = "disabled" if flag else "normal"
        for w in (host, discover_btn, check_btn, choose_btn):
            w.configure(state=st)
        cancel_btn.configure(state="normal" if flag else "disabled")
        root.protocol("WM_DELETE_WINDOW", root.bell if flag else root.destroy)
        if not flag:
            caps = state["caps"]
            # Connexion instable ou perdue : actions désactivées, comme sur Mac.
            ok = caps is not None and state["failures"] == 0
            print_btn.configure(state="normal" if ok and can_print(caps) else "disabled")
            scan_btn.configure(state="normal" if (ok and caps["scan_jpeg"] and caps["scan_dpi"]) else "disabled")
        else:
            print_btn.configure(state="disabled")
            scan_btn.configure(state="disabled")

    def format_supplies(caps):
        if caps["supplies"]:
            parts = []
            for s in caps["supplies"]:
                val = f"{s['pct']} %" if s["pct"].isdigit() else ("OK" if s["pct"] == "ok" else "—")
                parts.append(f"{s['name']} {val}")
            return " · ".join(parts)
        return f"Noir {caps['k']} %  ·  Couleurs {caps['c']} %"

    def apply_caps(caps):
        state["caps"] = caps
        alerts = " · ".join(caps["alerts"]) or ("Alignement recommandé" if caps["align"] else "Prête")
        summary_var.set(f"{caps['model']}  |  {format_supplies(caps)}  |  {alerts}")
        fmts = [lbl for flag, lbl in ((caps["print_pdf"], "PDF"), (caps["print_raster"], "PWG/URF"), (caps["print_jpeg"], "JPEG")) if flag]
        usb_line = f"\nUSB local détecté : {', '.join(state['hints'])}" if state["hints"] else ""
        info_var.set(
            f"Modèle : {caps['model']}\n"
            f"Firmware : {caps['fw']}\n"
            f"Adresse : {caps['ip']}\n"
            f"Formats IPP : {', '.join(fmts) or '—'}\n"
            f"Consommables : {format_supplies(caps)}\n"
            f"File d’attente : {caps['queue']}\n"
            f"Alertes : {' · '.join(caps['alerts']) if caps['alerts'] else 'Aucune'}\n"
            f"Formats papier : {', '.join(MEDIA[i][1] for i in caps['media'])}\n"
            f"Résolutions scanner : {', '.join(str(d) + ' ppp' for d in caps['scan_dpi']) or 'Indisponible'}"
            f"{usb_line}"
        )
        side_opts = ["Recto", "Recto verso automatique"] if caps["print_auto_duplex"] else ["Recto"]
        p_sides_box.configure(values=side_opts)
        if p_sides.get() not in side_opts:
            p_sides.set(side_opts[0])
        src_labels = [lbl for _, lbl in caps["scan_sources"]]
        s_source_box.configure(values=src_labels)
        if s_source.get() not in src_labels:
            s_source.set(src_labels[0])
        if caps["scan_dpi"]:
            s_dpi_box.configure(values=[str(d) for d in caps["scan_dpi"]])
            if s_dpi.get() not in [str(d) for d in caps["scan_dpi"]]:
                s_dpi.set(str(caps["scan_dpi"][-1]))
        if MEDIA[0][1] not in [MEDIA[i][1] for i in caps["media"]] and caps["media"]:
            p_media.set(MEDIA[caps["media"][0]][1])

    def plan(now=None):
        delay = next_delay(state["online"], state["failures"], True)
        state["due"] = None if delay is None or not state["ip"] else (now or time.monotonic()) + delay

    def connected(addr, caps):
        # Choix mémorisé par identifiant pendant la session, pas par position dans la liste.
        ep = state["discovered"].get(host_var.get().strip(), {})
        state["chosen_uuid"] = caps.get("uuid") or ep.get("uuid") or state.get("chosen_uuid")
        state["chosen_name"] = ep.get("name") or state.get("chosen_name")
        state["ip"] = addr
        state["online"] = True
        state["failures"] = 0
        if caps.get("full_raw"):
            state["full_raw"], state["full_at"], state["full_ip"] = caps["full_raw"], time.monotonic(), addr
        apply_caps(caps)
        if not state["busy"]:
            set_busy(False)

    def lost(message):
        # Après deux échecs : imprimante déclarée perdue, actions désactivées, recherche espacée.
        state["online"] = False
        state["caps"] = None
        state["full_raw"] = None
        summary_var.set("Imprimante non détectée.")
        status.set(message)
        set_busy(False)

    def poll_replies():
        while not replies.empty():
            job, addr, value, silent = replies.get()
            if silent:
                state["polling"] = False
                if not state["busy"]:
                    if isinstance(value, dict):
                        if state["failures"]:
                            status.set("Connectée.")
                        connected(addr, value)
                    else:
                        state["failures"] += 1
                        state["full_ip"] = None  # Après un échec, la prochaine lecture est complète.
                        if state["failures"] == 1 and state["online"]:
                            status.set("Connexion instable, nouvelle tentative…")
                            set_busy(False)
                        else:
                            lost("Imprimante non détectée. Nouvelle tentative automatique.")
                    plan()
                continue
            if job == "discover":
                eps, hints = value
                state["hints"] = hints
                state["discovered"] = {f"{ep['name']} ({ep['ip']})": ep for ep in eps}
                host.configure(values=list(state["discovered"].keys()))
                set_busy(False)
                if eps:
                    ep = eps[pick_endpoint(eps, state.get("chosen_uuid"), state.get("chosen_name"))]
                    host_var.set(f"{ep['name']} ({ep['ip']})")
                    status.set(f"{len(eps)} imprimante(s) détectée(s).")
                    start("status")
                else:
                    status.set("Aucune imprimante mDNS détectée. Saisissez l’adresse IPv4.")
                return
            if job == "status" and isinstance(value, dict):
                connected(addr, value)
                status.set("Connectée.")
            elif isinstance(value, bytes):
                path = filedialog.asksaveasfilename(defaultextension=".jpg", filetypes=[("JPEG", "*.jpg")])
                try:
                    if path:
                        Path(path).write_bytes(value)
                    status.set("Enregistré." if path else "Export annulé.")
                except OSError:
                    status.set("Écriture impossible.")
            else:
                status.set(str(value))
                if job == "status":
                    state["online"] = False
                    state["failures"] = max(state["failures"], 2)
            set_busy(False)
            plan()
            if job == "print" and state["ip"]:
                start("status", silent=True)
        if state["busy"] or state["polling"]:
            root.after(100, poll_replies)

    def resolve_endpoint():
        text = host_var.get().strip()
        if text in state["discovered"]:
            ep = state["discovered"][text]
            return address(ep["ip"], allow_loopback=ep["usb"], port=ep["port"]), ep
        ip = address(text)
        return ip, {"ip": str(ip), "port": 631, "rp": "/ipp/print", "scan_port": 80, "scan_path": "/eSCL", "usb": False}

    def choose_file():
        nonlocal file_path, file_kind
        types = [("JPEG ou PDF", "*.jpg *.jpeg *.pdf")]
        if importlib.util.find_spec("PIL") is not None:
            types.append(("Images PNG/BMP/WebP", "*.png *.bmp *.webp"))
        name = filedialog.askopenfilename(filetypes=types)
        if not name:
            return
        try:
            kind, _ = validate_document(name)
        except OSError:
            status.set("Fichier invalide ou trop volumineux.")
            return
        file_path = name
        file_kind = kind
        file_var.set(Path(name).name)
        set_busy(False)

    def start(job, silent=False, light=False):
        if state["busy"] or (silent and state["polling"]):
            return
        if job == "discover":
            set_busy(True)
            status.set("Recherche locale…")
            Thread(target=lambda: replies.put(("discover", None, discover_printers(), False)), daemon=True).start()
            root.after(100, poll_replies)
            return
        try:
            ip, ep = resolve_endpoint()
        except ValueError:
            if not silent:
                status.set("Adresse IPv4 privée requise.")
            return
        if job != "status" and ip != state["ip"]:
            status.set("Vérifiez d’abord l’imprimante.")
            return
        data = b""
        copies = 1
        mode = 0
        dpi = 300
        sides = "one-sided"
        scan_src = "platen"
        caps = state["caps"]
        model = caps["raw_model"] if (caps and job != "status") else None
        if job == "print":
            if not file_path or not can_print(caps):
                return
            try:
                kind, data = validate_document(file_path)
                copies = max(1, min(10, int(p_copies.get())))
            except (OSError, ValueError):
                status.set("Vérifiez le document et les exemplaires (1 à 10).")
                return
            gray = p_mode.get() == "Noir et blanc"
            if kind in ("jpeg", "image") and not (kind == "jpeg" and (caps["print_jpeg"] or caps["print_pdf"])):
                raw = encode_plr0_from_image(file_path, gray=gray)
                if not raw:
                    status.set("Conversion raster impossible pour cette imprimante.")
                    return
                data = raw
            media_idx = next((int(k) for k, lbl in MEDIA if lbl == p_media.get()), 0)
            qual = next((int(k) for k, lbl in QUALITIES if lbl == p_qual.get()), 4)
            mode = pack_mode(gray, media_idx, qual, printing=True)
            sides = "two-sided-long-edge" if p_sides.get() == "Recto verso automatique" else "one-sided"
            op = f"Imprimer {copies} exemplaire(s) ({p_media.get()})"
        elif job == "scan":
            try:
                dpi = int(s_dpi.get())
            except ValueError:
                return
            mode = pack_mode(s_mode.get() == "Niveaux de gris", printing=False)
            scan_src = next((code for code, lbl in caps["scan_sources"] if lbl == s_source.get()), "platen")
            op = f"Numériser ({s_source.get()}, {s_mode.get()}, {dpi} ppp)"
        if job != "status":
            title = model or "Imprimante locale"
            if not messagebox.askokcancel(title, op + " ?\nTransfert non chiffré sur réseau de confiance.", default="cancel"):
                return
        cancel_ev.clear()
        if job == "status":
            state["last_read"] = time.monotonic()
        full_raw = state["full_raw"]
        if silent:
            state["polling"] = True
        else:
            set_busy(True)
            status.set("En cours…")

        def worker():
            try:
                if job == "print":
                    for _ in range(copies):
                        if cancel_ev.is_set():
                            raise InterruptedError
                        res = call_reader(
                            ip, "print", mode, 300, data, model=model, cancel_event=cancel_ev, proc_box=proc_box,
                            ipp_port=ep["port"], ipp_path=ep["rp"], escl_port=ep["scan_port"], escl_path=ep["scan_path"],
                            sides=sides, allow_loopback=ep["usb"],
                        )
                    replies.put((job, ip, res, silent))
                else:
                    res = call_reader(
                        ip, job, mode, dpi, b"", model=model, cancel_event=cancel_ev, proc_box=proc_box,
                        ipp_port=ep["port"], ipp_path=ep["rp"], escl_port=ep["scan_port"], escl_path=ep["scan_path"],
                        scan_source=scan_src, allow_loopback=ep["usb"], light=light and full_raw is not None, full_raw=full_raw,
                    )
                    replies.put((job, ip, res, silent))
            except InterruptedError:
                replies.put((job, ip, "Tâche arrêtée.", silent))
            except (OSError, ValueError, subprocess.SubprocessError):
                replies.put((job, None if job == "status" else state["ip"], "Vérifiez l’imprimante avant de réessayer.", silent))

        Thread(target=worker, daemon=True).start()
        root.after(100, poll_replies)

    def cancel_job():
        cancel_ev.set()
        p = proc_box.get("proc")
        if p and p.stdin:
            try:
                p.stdin.write(b"x")
                p.stdin.flush()
            except (OSError, ValueError):
                pass
        status.set("Arrêt demandé…")

    def network_check(now):
        # Toutes les 5 s : le poste a-t-il changé de réseau ? Lecture complète immédiate,
        # attente hors ligne remise à 10 s, recherche relancée si aucune imprimante n'est connue.
        if now - state["network_checked"] < 5:
            return
        state["network_checked"] = now
        current = local_address()
        if current == state["network"]:
            return
        state["network"] = current
        state["full_ip"] = None
        if not state["online"]:
            state["failures"] = 0
        if state["ip"]:
            state["due"] = now
        elif not state["busy"]:
            start("discover")

    def periodic():
        # Vérifie chaque seconde si une lecture est due. Fenêtre inactive : aucune lecture.
        now = time.monotonic()
        network_check(now)
        due = state["due"]
        if (due is not None and now >= due and now - state["last_read"] >= 3 and not state["busy"]
                and not state["polling"] and root.focus_displayof() is not None):
            ip = state["ip"]
            light = (state["full_raw"] is not None and state["full_ip"] == ip and now - state["full_at"] < 300)
            start("status", silent=True, light=light)
        root.after(1000, periodic)

    discover_btn.configure(command=lambda: start("discover"))
    check_btn.configure(command=lambda: start("status"))
    choose_btn.configure(command=choose_file)
    print_btn.configure(command=lambda: start("print"))
    scan_btn.configure(command=lambda: start("scan"))
    cancel_btn.configure(command=cancel_job)
    root.after(1000, periodic)
    root.after(200, lambda: start("discover"))
    root.mainloop()


if __name__ == "__main__":
    main()
