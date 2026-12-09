"""Unit tests for mde-backend-maint (W1482). Nothing here runs a real command: `ro` and the health probe are stubbed, `--dry-run` covers `sh`.
Run: python3 -m unittest -v test_maint   (from this directory; works on the server's Python 3.6 too)"""
import importlib.machinery, importlib.util, json, os, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))

def load():
    loader = importlib.machinery.SourceFileLoader("maint", os.path.join(HERE, "mde-backend-maint"))
    spec = importlib.util.spec_from_loader("maint", loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m

class Base(unittest.TestCase):
    def setUp(self):
        self.m = load()
        self.d = tempfile.mkdtemp()
        m = self.m
        m.DIR = self.d
        m.JOURNAL, m.LOCK, m.CANCEL, m.HIST = (os.path.join(self.d, n) for n in ("maint.json", "maint.lock", "maint.cancel", "history.jsonl"))
        m.SNAP = os.path.join(self.d, "snapshots")
        m.dry = True
        m.ro = lambda cmd: (0, "")  # no podman, no systemctl: nothing exists, nothing is failed, no reboot needed
        m.MIN_FREE = {}
        self.journal = lambda: json.load(open(m.JOURNAL))

class Plans(Base):
    def test_restart_dry_run_walks_every_phase_in_order_and_finishes(self):
        self.assertEqual(self.m.run("restart"), 0)
        j = self.journal()
        self.assertEqual((j["result"], j["phase"], j["dry_run"]), ("done", "done", True))
        order = [l.split("== ")[1].split()[0] for l in j["log"] if "== " in l]
        firsts = [p for i, p in enumerate(order) if p not in order[:i]]
        self.assertEqual(firsts, ["preflight", "snapshot", "drain", "stop", "start", "verify"])

    def test_stop_is_the_reverse_of_start_and_covers_the_whole_stack(self):
        self.m.run("restart")
        log = "\n".join(self.journal()["log"])
        stops = [l.split("stop ")[-1] for l in log.splitlines() if "== stop " in l]
        starts = [l.split("start ")[-1] for l in log.splitlines() if "== start " in l]
        names = [n for n, _ in self.m.STACK]
        self.assertEqual(stops, names)
        self.assertEqual(starts, list(reversed(names)))

    def test_a_reboot_plan_stops_nothing_and_reboots(self):
        self.m.run("reboot")
        log = "\n".join(self.journal()["log"])
        self.assertIn("[dry] systemctl reboot", log)
        self.assertNotIn("== stop ", log)

    def test_dry_run_leaves_no_history_line(self):
        self.m.run("restart")
        self.assertFalse(os.path.exists(self.m.HIST))

class Safety(Base):
    def test_a_red_preflight_blocks_a_real_run_before_anything_is_touched(self):
        self.m.dry = False
        self.m.MIN_FREE = {"/": 1 << 60}  # impossible: "/" can never have this much free
        self.assertEqual(self.m.run("restart"), 2)
        j = self.journal()
        self.assertEqual((j["result"], j["error"]), ("failed", "preflight blocked the run"))
        self.assertNotIn("== stop", "\n".join(j["log"]))

    def test_a_second_run_is_refused_while_the_lock_is_held(self):
        import fcntl
        held = open(self.m.LOCK, "w")
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.assertEqual(self.m.run("restart"), 3)

    def test_cancel_before_the_update_restarts_the_stack_and_reports_cancelled(self):
        open(self.m.CANCEL, "w").close()
        self.m.run("full")
        j = self.journal()
        self.assertEqual(j["result"], "cancelled")
        self.assertIn("cancelled before the update began", "\n".join(j["log"]))
        self.assertFalse(os.path.exists(self.m.CANCEL), "the request is consumed")

    def test_unit_commands_use_systemd_for_the_pod_and_a_private_scope_for_jellyfin(self):
        u = self.m.unit_cmd
        self.assertIn("container-sonarr.service", u("sonarr", "stop"))
        self.assertIn("container-nzbget.service", u("nzbget", "start"))
        start = u("jellyfin-V8", "start")
        self.assertTrue(start.startswith("systemd-run --scope") and start.endswith("podman start jellyfin-V8"))
        self.assertIn("-t 60", u("AIRSONIC", "stop"))

class Health(Base):
    def test_a_service_that_answers_401_is_up_and_one_that_never_answers_is_not(self):
        import urllib.error, urllib.request
        def fake(url, timeout=0):
            raise urllib.error.HTTPError(url, 401, "no", {}, None)
        orig = urllib.request.urlopen
        urllib.request.urlopen = fake
        try:
            self.assertTrue(self.m.healthy("http://x/", 5))
            def down(url, timeout=0):
                raise OSError("refused")
            urllib.request.urlopen = down
            self.m.time.sleep = lambda s: None
            self.assertFalse(self.m.healthy("http://x/", 0))
        finally:
            urllib.request.urlopen = orig

class Rollback(Base):
    def test_rollback_retags_pod_images_and_reports_the_plain_containers_it_leaves_alone(self):
        json.dump({"result": "done", "log": [], "containers": {}, "digests_before": {
            "sonarr": {"id": "aaaaaaaaaaaa1111", "image": "lscr.io/linuxserver/sonarr:latest"},
            "jellyfin-V8": {"id": "bbbbbbbbbbbb2222", "image": "docker.io/jellyfin/jellyfin:latest"},
            "x-infra": {"id": "cccc", "image": "podman-pause"}}}, open(self.m.JOURNAL, "w"))
        self.assertEqual(self.m.rollback(), 0)
        j = self.journal()
        log = "\n".join(j["log"])
        self.assertIn("[dry] podman tag aaaaaaaaaaaa1111 lscr.io/linuxserver/sonarr:latest", log)
        self.assertIn("container-sonarr.service", log)
        self.assertTrue(any("jellyfin-V8: not rolled back" in r for r in j["rollback"]))
        self.assertFalse(any("x-infra" in r for r in j["rollback"]), "the pod's infra container is ignored")
        self.assertNotIn("podman tag bbbb", log)

    def test_rollback_without_recorded_images_does_nothing(self):
        json.dump({"result": "done", "log": []}, open(self.m.JOURNAL, "w"))
        self.assertEqual(self.m.rollback(), 2)

class Status(Base):
    def test_the_journal_is_atomic_json_the_tv_can_read(self):
        self.m.run("restart")
        j = self.journal()
        for key in ("id", "plan", "result", "phase", "started", "ended", "containers", "log", "boot_id"):
            self.assertIn(key, j)

if __name__ == "__main__":
    unittest.main()
