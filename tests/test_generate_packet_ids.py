import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools import generate_packet_ids


REPORT = {
    "play": {
        "serverbound": {
            "minecraft:clientbound/status/ping": {"protocol_id": 0},
            "minecraft:clientbound/status/pong": {"protocol_id": 1},
        }
    }
}


class GeneratePacketIdsTests(unittest.TestCase):
    def test_unqualified_packet_id_names_itself(self):
        with self.assertRaisesRegex(ValueError, "unqualified packet id: unqualified_name"):
            generate_packet_ids.const_name("unqualified_name")

    def test_qualified_packet_id_becomes_a_const_name(self):
        self.assertEqual(generate_packet_ids.const_name("minecraft:clientbound/status/ping"), "CLIENTBOUND_STATUS_PING")

    def test_check_fails_when_output_is_missing_stale_or_matches(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "packets.json"
            out = Path(tmp) / "ids.rs"
            report.write_text(json.dumps(REPORT))
            version = {"protocol_version": 123, "name": "test"}
            check_argv = ["generate_packet_ids.py", "--report", str(report), "--out", str(out), "--check"]
            write_argv = check_argv[:-1]

            with patch.object(generate_packet_ids.lab, "version_info", return_value=version):
                with patch("sys.argv", check_argv):
                    self.assertEqual(generate_packet_ids.main(), 1)
                with patch("sys.argv", write_argv):
                    self.assertEqual(generate_packet_ids.main(), 0)
                with patch("sys.argv", check_argv):
                    self.assertEqual(generate_packet_ids.main(), 0)
                out.write_text(out.read_text() + "// stale\n")
                with patch("sys.argv", check_argv):
                    self.assertEqual(generate_packet_ids.main(), 1)


if __name__ == "__main__":
    unittest.main()
