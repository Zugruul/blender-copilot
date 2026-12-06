"""CoreClient against a fake core process (no Blender, no Rust build)."""

import os
import sys
import tempfile
import time
import unittest

import _paths  # noqa: F401

from blender_copilot import core_client
from blender_copilot.core_client import CoreClient

FAKE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fake_core.py")


def fake(mode, **kwargs):
    return CoreClient([sys.executable, FAKE, mode], **kwargs)


def wait_events(client, count, timeout=5.0):
    events = []
    deadline = time.monotonic() + timeout
    while len(events) < count and time.monotonic() < deadline:
        events.extend(client.poll())
        time.sleep(0.01)
    return events


class CoreClientTest(unittest.TestCase):
    def setUp(self):
        self.clients = []

    def tearDown(self):
        for client in self.clients:
            client.stop()

    def make(self, mode, **kwargs):
        client = fake(mode, **kwargs)
        self.clients.append(client)
        return client

    def test_reply_matches_request_by_id(self):
        client = self.make("echo")
        first = client.ask("one", {"mode": "OBJECT"})
        second = client.ask("two", {})
        self.assertNotEqual(first, second)
        self.assertEqual(set(client.pending()), {first, second})
        events = wait_events(client, 2)
        replies = {e["id"]: e for e in events if e["kind"] == "reply"}
        self.assertEqual(replies[first]["reply"]["text"], "answer to one")
        self.assertEqual(replies[second]["reply"]["text"], "answer to two")
        self.assertEqual(client.pending(), {})

    def test_out_of_order_replies(self):
        client = self.make("reverse")
        first = client.ask("one", {})
        second = client.ask("two", {})
        events = wait_events(client, 2)
        self.assertEqual([e["id"] for e in events], [second, first])
        self.assertEqual(events[1]["reply"]["text"], "answer to one")

    def test_core_missing(self):
        client = self.make("echo")
        client.command = [os.path.join(tempfile.gettempdir(), "no-such-copilot-cli")]
        request_id = client.ask("hello", {})
        events = wait_events(client, 1)
        self.assertEqual(events[0]["kind"], "error")
        self.assertEqual(events[0]["id"], request_id)
        self.assertEqual(
            events[0]["text"],
            "Rust core not found: set the Core path in the addon preferences.",
        )
        self.assertEqual(client.pending(), {})

    def test_no_command_is_core_missing(self):
        client = CoreClient(None)
        self.clients.append(client)
        client.ask("hello", {})
        events = wait_events(client, 1)
        self.assertIn("Rust core not found", events[0]["text"])

    def test_core_exits_mid_request_and_ask_restarts_it(self):
        client = self.make("exit_on_ask")
        request_id = client.ask("hello", {})
        events = wait_events(client, 1)
        self.assertEqual(events[0]["kind"], "error")
        self.assertEqual(events[0]["id"], request_id)
        self.assertEqual(
            events[0]["text"], "Rust core stopped (exit code 3). Ask restarts it."
        )
        self.assertFalse(client.is_running())
        client.command = [sys.executable, FAKE, "echo"]
        again = client.ask("again", {})
        events = wait_events(client, 1)
        self.assertEqual(events[0]["id"], again)
        self.assertEqual(events[0]["kind"], "reply")

    def test_version_mismatch(self):
        client = self.make("old")
        request_id = client.ask("hello", {})
        events = wait_events(client, 1)
        self.assertEqual(events[0]["kind"], "error")
        self.assertEqual(events[0]["id"], request_id)
        self.assertEqual(events[0]["text"], "Core version mismatch: rebuild copilot-cli.")
        # The answer of the old core is not shown.
        self.assertEqual(wait_events(client, 1, timeout=0.3), [])

    def test_bad_json_line_is_skipped_and_the_request_times_out(self):
        client = self.make("bad_json", reply_timeout=0.3)
        request_id = client.ask("hello", {})
        events = wait_events(client, 1, timeout=3.0)
        self.assertEqual(events[0]["kind"], "error")
        self.assertEqual(events[0]["id"], request_id)
        self.assertEqual(events[0]["text"], "No reply from the Rust core after 0.3 s.")

    def test_default_reply_timeout_is_25_s(self):
        self.assertEqual(core_client.REPLY_TIMEOUT_S, 25.0)
        self.assertEqual(core_client.PROTOCOL_VERSION, 2)

    def test_thinking_time_is_measured_from_the_request(self):
        now = [100.0]
        client = self.make("silent", clock=lambda: now[0])
        request_id = client.ask("hello", {})
        now[0] = 101.25
        self.assertAlmostEqual(client.elapsed(request_id), 1.25)
        self.assertIsNone(client.elapsed(request_id + 1000))

    def test_ask_sends_a_v2_line(self):
        client = self.make("echo")
        request_id = client.ask("one", {"mode": "OBJECT"})
        reply = wait_events(client, 1)[0]["reply"]
        self.assertEqual(reply["request"],
                         {"v": 2, "id": request_id, "type": "ask", "question": "one",
                          "context": {"mode": "OBJECT"}})

    def test_reset_sends_reset_and_gets_reset_done(self):
        client = self.make("echo")
        request_id = client.reset()
        events = wait_events(client, 1)
        self.assertEqual(events[0]["id"], request_id)
        self.assertEqual(events[0]["reply"]["type"], "reset_done")
        self.assertEqual(events[0]["reply"]["request"], {"type": "reset", "id": request_id})

    def test_drop_pending_hides_late_replies(self):
        client = self.make("delayed")
        client.ask("slow", {})
        self.assertTrue(client.pending())
        client.drop_pending()
        self.assertEqual(client.pending(), {})
        self.assertEqual(wait_events(client, 1, timeout=1.0), [])

    def test_reset_drops_pending_asks(self):
        client = self.make("delayed")
        client.ask("slow", {})
        reset_id = client.reset()
        events = wait_events(client, 2, timeout=1.0)
        self.assertEqual([e["id"] for e in events], [reset_id])

    def test_guide_requests(self):
        client = self.make("echo")
        p = client.progress("g1", {"mode": "EDIT_MESH"})
        g = client.goto_step("g1", 2, {"mode": "OBJECT"})
        c = client.cancel_guide("g1")
        events = {e["id"]: e["reply"] for e in wait_events(client, 3)}
        self.assertEqual(events[p]["request"],
                         {"type": "progress", "id": p, "guide": "g1",
                          "context": {"mode": "EDIT_MESH"}})
        self.assertEqual(events[g]["request"],
                         {"type": "guide_goto", "id": g, "guide": "g1", "step": 2,
                          "context": {"mode": "OBJECT"}})
        self.assertEqual(events[c]["request"],
                         {"type": "guide_cancel", "id": c, "guide": "g1"})
        self.assertTrue(all(r["type"] == "guide_step" for r in events.values()))

    def test_stop_ends_the_process(self):
        client = self.make("silent")
        client.ask("hello", {})
        self.assertTrue(client.is_running())
        client.stop()
        self.assertFalse(client.is_running())
        self.assertEqual(client.pending(), {})


class ResolveCommandTest(unittest.TestCase):
    def test_preference_wins(self):
        cmd = core_client.resolve_command("C:/x/copilot-cli.exe", {"BLENDER_COPILOT_CORE": "/env"}, "/addon")
        self.assertEqual(cmd, ["C:/x/copilot-cli.exe", "serve", "--stdio"])

    def test_env_next(self):
        cmd = core_client.resolve_command("  ", {"BLENDER_COPILOT_CORE": "/env/core"}, "/addon")
        self.assertEqual(cmd, ["/env/core", "serve", "--stdio"])

    def test_bundled_binary_last(self):
        with tempfile.TemporaryDirectory() as addon_dir:
            os.mkdir(os.path.join(addon_dir, "bin"))
            name = "copilot-cli.exe" if os.name == "nt" else "copilot-cli"
            path = os.path.join(addon_dir, "bin", name)
            with open(path, "w", encoding="utf-8") as f:
                f.write("")
            self.assertEqual(core_client.resolve_command("", {}, addon_dir), [path, "serve", "--stdio"])
            self.assertIsNone(core_client.resolve_command("", {}, os.path.join(addon_dir, "bin")))


if __name__ == "__main__":
    unittest.main()
