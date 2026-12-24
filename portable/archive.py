"""Contrôle de l'architecture réelle d'un exécutable, pour les archives de distribution."""
import struct

MACHO_ARCHS = {0x01000007: "x86_64", 0x0100000C: "arm64"}


def architecture_ok(binary, system, expected):
    """Windows : machine PE (0x8664, 0x14C). Linux : (classe ELF, machine). macOS : ensemble d'architectures Mach-O universel."""
    if system == "windows":
        if binary[:2] != b"MZ":
            return False
        pe = struct.unpack_from("<I", binary, 0x3C)[0]
        return binary[pe:pe + 4] == b"PE\0\0" and struct.unpack_from("<H", binary, pe + 4)[0] == expected
    if system == "macos":
        if binary[:4] != b"\xca\xfe\xba\xbe":
            return False
        count = struct.unpack_from(">I", binary, 4)[0]
        found = {MACHO_ARCHS.get(struct.unpack_from(">I", binary, 8 + 20 * i)[0]) for i in range(count)}
        return found == expected
    return binary[:4] == b"\x7fELF" and (binary[4], struct.unpack_from("<H", binary, 18)[0]) == expected
