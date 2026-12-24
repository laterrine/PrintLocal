"""Diagnostic limité à une adresse locale, sans collecte de texte libre."""
import concurrent.futures
import datetime
import http.client
import json
import os
import pathlib
import re
import socket
import struct
import xml.etree.ElementTree as ET

HOST = "192.168.223.1"
LIMIT = 262144
SERVICES = ("_ipp", "_ipps", "_uscan", "_uscans", "_scanner", "_http", "_https")
FORMATS = {"application/pdf", "image/jpeg", "image/png", "image/pwg-raster",
           "image/urf", "image/tiff", "application/postscript", "application/pclm"}
MODELS = r"(?:HP )?DeskJet [1-9]\d{3}(?: (?:All-in-One (?:Printer )?)?series)?"
UNKNOWN = "inconnu"


def collect(result, key, value):
    if key in ("printer-make-and-model", "makeandmodel", "productname", "modelname", "makeandmodelfamily"):
        if re.fullmatch(MODELS, value, re.I):
            result["modele"] = value
    elif key in ("printer-firmware-string-version", "firmwarerevision", "firmwareversion"):
        if re.fullmatch(r"(?:TJP[0-9]FN[0-9]{4}[A-Z]{2}|[A-Z]{2,9}\d{3,8}[A-Z]{0,3}|\d{1,5}(?:\.\d{1,5}){1,4})", value):
            result["firmware"] = value
    elif key in ("document-format-supported", "documentformat", "documentformatext") and value.lower() in FORMATS:
        result.setdefault("formats", []).append(value.lower())
    elif key in ("colormode", "print-color-mode-supported", "sides-supported") and value in (
            "RGB24", "Grayscale8", "BlackAndWhite1", "color", "monochrome", "auto", "auto-monochrome",
            "one-sided", "two-sided-long-edge", "two-sided-short-edge"):
        result.setdefault("modes", []).append(value)
    elif key in ("xresolution", "yresolution") and value in ("75","100","150","200","300","600","1200","2400"):
        result.setdefault(key, []).append(int(value))


def xml_data(data, service):
    source = data.decode("utf-8-sig")
    if "\x00" in source or "<!DOCTYPE" in source.upper():
        raise ValueError
    root = ET.fromstring(source)
    def tag(element):
        return element.tag.split("}")[-1].lower()
    roots = {"eSCL": ("scannercapabilities",), "LEDM": ("discoverytree",),
             "Produit": ("productconfig", "productconfigdyn")}
    if tag(root) not in roots[service]:
        raise ValueError
    result = {}
    for item in root.iter():
        key = tag(item)
        if key in ("platen", "adf"):
            result[key] = True
        collect(result, key, (item.text or "").strip())
    return result


def field(value):
    return struct.pack(">H", len(value)) + value


def attributes():
    # IPP 1.1 Get-Printer-Attributes, request-id 1
    body = b"\x01\x01\x00\x0b\x00\x00\x00\x01\x01"
    for marker, key, value in [(b"G", b"attributes-charset", b"utf-8"),
                               (b"H", b"attributes-natural-language", b"en"),
                               (b"E", b"printer-uri", f"ipp://{HOST}/ipp/print".encode())]:
        body += marker + field(key) + field(value)
    key = b"requested-attributes"
    for name in (b"printer-make-and-model", b"printer-firmware-string-version",
                 b"document-format-supported", b"print-color-mode-supported", b"sides-supported"):
        body += b"D" + field(key) + field(name)
        key = b""
    return body + b"\x03"


def ipp_data(data):
    if len(data) < 9 or data[0] not in (1,2) or data[2] or data[8] != 1 or data[4:8] != b"\0\0\0\1":
        raise ValueError
    pos, group, key, result = 8, 0, "", {}
    def read():
        nonlocal pos
        size = struct.unpack_from(">H", data, pos)[0]
        pos += 2 + size
        if pos > len(data):
            raise ValueError
        return data[pos-size:pos].decode("utf8", "replace")
    while pos < len(data):
        marker = data[pos]
        pos += 1
        if marker == 3:
            if group != 4:
                raise ValueError
            return result
        if marker < 16:
            group, key = marker, ""
        else:
            key = read() or key
            value = read()
            if group == 4:
                collect(result, key, value)
    raise ValueError


def probe(service, path):
    ipp = service == "IPP"
    conn = http.client.HTTPConnection(HOST, 631 if ipp else 80, timeout=6)
    result = {"etat": UNKNOWN}
    try:
        if ipp:
            conn.request("POST", path, attributes(), {"Content-Type":"application/ipp"})
        else:
            conn.request("GET", path)
        response = conn.getresponse()
        result["http"] = response.status
        if response.status != 200:
            return result
        data = response.read(LIMIT+1)
        if len(data) > LIMIT:
            return result
        if service == "EWS":
            if b"html" in data.lower() and re.search(rb"deskjet|hewlett.packard|hp embedded", data, re.I):
                result["etat"] = "page HP probable"
            return result
        if ipp and response.headers.get_content_type() not in ("application/ipp", "text/plain"):
            return result
        result.update(ipp_data(data) if ipp else xml_data(data, service))
        for key, value in result.items():
            if isinstance(value, list):
                result[key] = list(dict.fromkeys(value))
        result["etat"] = "réponse reconnue"
    except (OSError, ValueError, ET.ParseError, struct.error, http.client.HTTPException):
        pass
    finally:
        conn.close()
    return result


def dns_name(buf, offset):
    labels, end = [], None
    for _ in range(64):
        n = buf[offset]
        offset += 1
        if n == 0:
            return b".".join(labels).lower(), end or offset
        if n >= 192:
            end = end or offset+1
            offset = ((n & 63)<<8) + buf[offset]
        elif n <= 63:
            labels.append(buf[offset:offset+n])
            offset += n
        else:
            raise ValueError
    raise ValueError


def advertised(data):
    ident, flags, questions, answers, _, _ = struct.unpack_from(">6H", data)
    if ident not in (0, 123) or not flags & 32768:
        return set()
    offset, found = 12, set()
    for _ in range(questions):
        offset = dns_name(data, offset)[1]+4
    for _ in range(answers):
        name, offset = dns_name(data, offset)
        kind, cls, ttl, size = struct.unpack_from(">HHIH", data, offset)
        offset += 10
        if offset+size > len(data):
            raise ValueError
        if kind == 12 and cls & 32767 == 1 and ttl and dns_name(data, offset)[1] == offset+size:
            for service in SERVICES:
                if name == (service+"._tcp.local").encode():
                    found.add(service+"._tcp")
        offset += size
    return found


def discovery():
    # Questions PTR unicast vers la seule cible, sans inventorier le LAN.
    found = set()
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.settimeout(2)
            sock.connect((HOST, 5353))
            for name in SERVICES:
                sock.send(struct.pack(">6H", 123,0,1,0,0,0) + bytes([len(name)]) +
                          name.encode()+b"\x04_tcp\x05local\0\0\x0c\0\x01")
            for _ in SERVICES:
                found.update(advertised(sock.recv(8192)))
    except (OSError, IndexError, ValueError, struct.error):
        pass
    return sorted(found) or UNKNOWN


def main():
    endpoints = {"IPP":"/ipp/print", "EWS":"/", "eSCL":"/eSCL/ScannerCapabilities",
                 "LEDM":"/DevMgmt/DiscoveryTree.xml", "Produit":"/DevMgmt/ProductConfigDyn.xml"}
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        dns = pool.submit(discovery)
        futures = {k:pool.submit(probe,k,v) for k,v in endpoints.items()}
        result = {k:v.result() for k,v in futures.items()}
        result["DNS-SD"] = dns.result()
    result["accessibilite"] = ("réponse réseau" if result["DNS-SD"] != UNKNOWN or
                               any("http" in result[k] for k in endpoints) else UNKNOWN)
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    result["utc"] = now
    folder = pathlib.Path(__file__).resolve().parents[1] / "reports"
    if folder.is_symlink():
        raise ValueError("Dossier de rapports non valide")
    folder.mkdir(mode=0o700, exist_ok=True)
    path = folder / (now+".json")
    with os.fdopen(os.open(path, os.O_CREAT|os.O_EXCL|os.O_WRONLY, 0o600), "w") as out:
        json.dump(result, out, ensure_ascii=False, indent=2)
    print(path.name, result["accessibilite"])


if __name__ == "__main__":
    main()
