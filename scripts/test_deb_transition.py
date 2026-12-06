import gzip
import importlib.util
import io
from pathlib import Path
import tarfile
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("deb_transition", Path(__file__).with_name("deb-transition.py"))
transition = importlib.util.module_from_spec(spec)
spec.loader.exec_module(transition)


def control(text):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w") as out:
        entry = tarfile.TarInfo("./control")
        entry.size = len(text)
        out.addfile(entry, io.BytesIO(text))
    return gzip.compress(data.getvalue())


def ar(entries):
    result = b"!<arch>\n"
    for name, body in entries:
        result += (name.encode().ljust(16) + b"0".ljust(12) + b"0".ljust(6) +
                   b"0".ljust(6) + b"100644".ljust(8) + str(len(body)).encode().ljust(10) +
                   b"`\n" + body + (b"\n" if len(body) % 2 else b""))
    return result


class Transition(unittest.TestCase):
    def test_real_rewrite_preserves_input_payload_and_refuses_overwrite(self):
        payload = b"synthetic compressed payload, never executed"
        original = ar([("debian-binary", b"2.0\n"),
                       ("control.tar.gz", control(b"Package: brassmc\nVersion: 2.0.0\n")),
                       ("data.tar.gz", payload)])
        with tempfile.TemporaryDirectory() as folder:
            source, dest = Path(folder)/"in.deb", Path(folder)/"out.deb"
            source.write_bytes(original)
            transition.rewrite(source, dest)
            self.assertEqual(source.read_bytes(), original)
            self.assertIn(payload, dest.read_bytes())
            with self.assertRaises(FileExistsError):
                transition.rewrite(source, dest)
            # Read ar's actual control member back, not a duplicated expected producer.
            data = dest.read_bytes()
            at = 8
            seen_payload = False
            while at < len(data):
                length = int(data[at+48:at+58])
                if data[at:at+16].strip() == b"data.tar.gz":
                    self.assertEqual(data[at+60:at+60+length], payload)
                    seen_payload = True
                if data[at:at+16].strip() == b"control.tar.gz":
                    with tarfile.open(fileobj=io.BytesIO(gzip.decompress(data[at+60:at+60+length]))) as archive:
                        text = archive.extractfile("./control").read().decode()
                    self.assertIn("Breaks: mc-server-manager (<= 2.0.0), zincmc (<= 2.0.0)", text)
                    self.assertIn("Replaces: mc-server-manager (<= 2.0.0), zincmc (<= 2.0.0)", text)
                    self.assertIn("Provides: mc-server-manager (= 2.0.0), zincmc (= 2.0.0)", text)
                at += 60 + length + length % 2
            self.assertTrue(seen_payload)

    def test_rejects_foreign_and_existing_relationships(self):
        for text in [b"Package: other\nVersion: 2.0.0\n",
                     b"Package: brassmc\nVersion: 2.0.0\nBreaks: anything\n",
                     b"Package: brassmc\nVersion: bad\n",
                     b"Package: zincmc\nVersion: 2.0.0\n"]:
            with self.assertRaises(ValueError):
                transition.control_archive(control(text))


if __name__ == "__main__":
    unittest.main()
