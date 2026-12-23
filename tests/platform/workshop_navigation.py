"""The anonymous search window must return only a numeric item selected in official Workshop."""
import runpy
import unittest
from pathlib import Path
route = runpy.run_path(str(Path(__file__).resolve().parents[2] / "scripts/mosaic-workshop-browser"))["route"]

class Paths(unittest.TestCase):
    def test_allowed(self):
        self.assertEqual(route("https://steamcommunity.com/workshop/browse/?appid=431960&searchtext=Blue"), ("browse",None))
        self.assertEqual(route("https://steamcommunity.com/sharedfiles/filedetails/?id=73"), ("item","73"))
    def test_invalid(self):
        for url in [
            "https://steamcommunity.com/login/", "steam://open/downloads", "file:///tmp/x",
            "https://steamcommunity.com.example/workshop/browse/?appid=431960",
            "https://steamcommunity.com@localhost/workshop/browse/?appid=431960",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=1&id=2",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=0",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=99999999999999999999999",
            "https://steamcommunity.com/workshop/browse/?appid=1",
        ]:
            with self.subTest(url=url): self.assertEqual(route(url), ("deny",None))

if __name__=="__main__": unittest.main()
