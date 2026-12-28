"""Fabrique un petit fichier FLAC (une mélodie de synthèse, sans droits d'auteur), sans dépendance."""
import hashlib, math, struct

RATE, BLOCK = 8000, 4000
_CODE = {8000: 4, 44100: 9}


def _crc(data, poly, bits):
    r, top, mask = 0, 1 << (bits - 1), (1 << bits) - 1
    for b in data:
        r ^= b << (bits - 8)
        for _ in range(8):
            r = ((r << 1) ^ poly if r & top else r << 1) & mask
    return r


def flac(title, artist, album="Essais", seconds=6, notes=(262, 330, 392, 523)):
    total = RATE * seconds
    pcm = [int(9000 * math.sin(2 * math.pi * notes[i // (RATE // 2) % len(notes)] * i / RATE)) for i in range(total)]
    raw = struct.pack(f"<{total}h", *pcm)
    info = struct.pack(">HH", BLOCK, BLOCK) + bytes(6) + ((RATE << 44) | (0 << 41) | (15 << 36) | total).to_bytes(8, "big") + hashlib.md5(raw).digest()
    tags = [f"TITLE={title}", f"ARTIST={artist}", f"ALBUMARTIST={artist}", f"ALBUM={album}", "TRACKNUMBER=1"]
    note = struct.pack("<I", 0) + struct.pack("<I", len(tags)) + b"".join(struct.pack("<I", len(t.encode())) + t.encode() for t in tags)
    out = b"fLaC" + b"\x00" + len(info).to_bytes(3, "big") + info + b"\x84" + len(note).to_bytes(3, "big") + note
    for n in range(total // BLOCK):
        # Blocs de taille fixe, mono, 16 bits, échantillons non compressés.
        head = bytes([0xFF, 0xF8, 0x70 | _CODE[RATE], 0x08]) + chr(n).encode() + struct.pack(">H", BLOCK - 1)
        head += bytes([_crc(head, 0x07, 8)])
        frame = head + b"\x02" + struct.pack(f">{BLOCK}h", *pcm[n * BLOCK:(n + 1) * BLOCK])
        out += frame + struct.pack(">H", _crc(frame, 0x8005, 16))
    return out


if __name__ == "__main__":
    import sys
    open(sys.argv[1], "wb").write(flac("Morceau d'essai", "Synthese"))
