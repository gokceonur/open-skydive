"""Tests for slack_mcp.py. Run: python3 -m unittest discover integrations/slack"""

import json
import os
import tempfile
import unittest

import slack_mcp

CHANNELS = {
    "team": "T0AAAAAAAA1",
    "channels": [
        {"name": "ft-42-login-yenileme", "id": "C0AAAAAAA42", "about": "Login yenileme: token süresi dolunca yönlendir"},
        {"name": "ft-57-recipe-search-in-the-cookbook", "id": "C0AAAAAAA57", "about": "Recipe search, in the cookbook and on the web"},
        {"name": "ft-61-recipe-photos", "id": "C0AAAAAAA61", "about": "Photos for every recipe"},
        {"name": "general", "id": "C0AAAAAAA01"},
        {"name": "ft-70-cart-total-in-the-footer", "id": "C0AAAAAAA70", "about": "The cart total in the footer"},
        {"name": "ft-71-cartoon-stickers", "id": "C0AAAAAAA71", "about": "Cartoon stickers for messages"},
        {"name": "ft-72-cook-timer-in-the-top-bar", "id": "C0AAAAAAA72", "about": "A cook timer in the top bar"},
        {"name": "ft-12-recipe-cards", "id": "C0AAAAAAA12", "about": "Recipe cards, the first version", "archived": True},
        {"name": "ft-13-cook-timer-sounds", "id": "C0AAAAAAA13", "archived": True},
        # Left out: an ID that is not one, and a channel of a team that has no good ID.
        {"name": "broken", "id": "x&team=evil"},
        {"name": "elsewhere", "id": "C0AAAAAAA99", "team": "javascript:1"},
    ],
}


def slack(channels=CHANNELS):
    folder = tempfile.mkdtemp()
    path = os.path.join(folder, "slack-channels.json")
    with open(path, "w") as f:
        json.dump(channels, f)
    opened = []
    return slack_mcp.Slack(path, opened.append), opened


class Opening(unittest.TestCase):
    def test_a_channel_is_opened_by_the_number_in_its_name(self):
        s, opened = slack()
        self.assertTrue(s.open_channel({"name": "42"}).startswith("opened #ft-42-login-yenileme in Slack."))
        self.assertEqual(opened, ["slack://channel?team=T0AAAAAAAA1&id=C0AAAAAAA42"])
        for said in ("ft-57", "SHOP 57", "#ft-57-recipe-search-in-the-cookbook", "57 numaralı kanal"):
            s, opened = slack()
            s.open_channel({"name": said})
            self.assertEqual(opened, ["slack://channel?team=T0AAAAAAAA1&id=C0AAAAAAA57"], said)

    def test_a_channel_is_opened_by_words_of_its_name_or_of_what_it_is_about(self):
        s, opened = slack()
        s.open_channel({"name": "login yenileme"})
        s.open_channel({"name": "cookbook"})
        s.open_channel({"name": "general"})
        # A Turkish ending on the word, and a word from what the channel is about.
        s.open_channel({"name": "token'ı yönlendirme"})
        self.assertEqual([url[-3:] for url in opened], ["A42", "A57", "A01", "A42"])
        # "cartoon" is not "cart", though one begins with the other, and
        # "cookbook" above was not "cook".
        s, opened = slack()
        s.open_channel({"name": "cartoon"})
        s.open_channel({"name": "Slack'te footer kanalı"})
        # Short words fit as whole words.
        s.open_channel({"name": "top bar"})
        self.assertEqual([url[-3:] for url in opened], ["A71", "A70", "A72"])

    def test_several_fits_open_nothing_and_are_named(self):
        s, opened = slack()
        with self.assertRaisesRegex(slack_mcp.Refused, "2 channels fit .recipe.: #ft-57.*#ft-61"):
            s.open_channel({"name": "recipe"})
        self.assertEqual(opened, [])

    def test_a_channel_in_use_comes_before_an_archived_one(self):
        s, opened = slack()
        # "recipe" fits two channels in use and an archived one: the archived one is not named.
        with self.assertRaisesRegex(slack_mcp.Refused, "2 channels fit .recipe.: #ft-57.*#ft-61") as raised:
            s.open_channel({"name": "recipe"})
        self.assertNotIn("ft-12", str(raised.exception))
        # "cook timer" fits one in use and one archived: the one in use opens.
        s.open_channel({"name": "cook timer"})
        # An archived channel is still opened when it alone fits, or by its number.
        s.open_channel({"name": "cards"})
        s.open_channel({"name": "13"})
        self.assertEqual([url[-3:] for url in opened], ["A72", "A12", "A13"])
        # When nothing fits, only the channels in use are listed.
        with self.assertRaises(slack_mcp.Refused) as raised:
            s.open_channel({"name": "99"})
        self.assertNotIn("ft-12", str(raised.exception))

    def test_an_old_list_is_named_when_a_channel_is_missing(self):
        s, opened = slack()
        # A list changed today says nothing about its age.
        with self.assertRaises(slack_mcp.Refused) as raised:
            s.open_channel({"name": "99"})
        self.assertNotIn("last changed", str(raised.exception))
        # Nine days on, a channel made since then may be the one that is missing.
        s.now = lambda: os.path.getmtime(s.path) + 9 * 86400 + 60
        with self.assertRaisesRegex(slack_mcp.Refused, "last changed 9 days ago: a channel made since then is not in it"):
            s.open_channel({"name": "99"})
        # A channel that is found opens as before, however old the list is.
        s.open_channel({"name": "57"})
        self.assertEqual(len(opened), 1)

    def test_no_fit_lists_the_channels_and_says_why_a_number_may_miss(self):
        s, opened = slack()
        with self.assertRaisesRegex(slack_mcp.Refused, "no channel fits .99.*its epic has another number.*#ft-42-login-yenileme"):
            s.open_channel({"name": "99"})
        with self.assertRaisesRegex(slack_mcp.Refused, "say which channel"):
            s.open_channel({"name": "  "})
        # Small words name nothing.
        with self.assertRaisesRegex(slack_mcp.Refused, "no channel fits"):
            s.open_channel({"name": "ft the"})
        self.assertEqual(opened, [])

    def test_only_an_id_gets_into_the_link(self):
        _, channels = slack_mcp.load(slack()[0].path)
        self.assertEqual(len(channels), 9)
        self.assertNotIn("broken", [c["name"] for c in channels])
        self.assertNotIn("elsewhere", [c["name"] for c in channels])
        s, opened = slack()
        for name in ("broken", "elsewhere"):
            with self.assertRaises(slack_mcp.Refused):
                s.open_channel({"name": name})
        self.assertEqual(opened, [])

    def test_a_missing_file_says_so(self):
        s = slack_mcp.Slack("/nonexistent/slack-channels.json", lambda url: self.fail("opened"))
        with self.assertRaisesRegex(slack_mcp.Refused, "no channels are known"):
            s.open_channel({"name": "42"})
        s, _ = slack({"team": "not an id", "channels": CHANNELS["channels"]})
        with self.assertRaisesRegex(slack_mcp.Refused, "no channels are known"):
            s.open_channel({"name": "42"})


class Protocol(unittest.TestCase):
    def call(self, s, method, params=None):
        return slack_mcp.handle(s, {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}})

    def test_the_handshake_the_tool_and_an_error(self):
        s, opened = slack()
        init = self.call(s, "initialize")["result"]
        self.assertIn("do not press keys", init["instructions"])
        self.assertLess(len(init["instructions"]), 1500)
        # The model opened a channel nobody had named for "Slack'teki
        # mesajı gönder". Both texts it reads say that this only opens.
        self.assertIn("sends, writes and reads no message", init["instructions"])
        self.assertIn("never one that you picked yourself", init["instructions"])
        described = self.call(s, "tools/list")["result"]["tools"][0]["description"]
        self.assertIn("It only opens: it sends no message.", described)
        self.assertIsNone(slack_mcp.handle(s, {"jsonrpc": "2.0", "method": "notifications/initialized"}))
        self.assertEqual([t["name"] for t in self.call(s, "tools/list")["result"]["tools"]], ["open_channel"])
        ok = self.call(s, "tools/call", {"name": "open_channel", "arguments": {"name": "42"}})["result"]
        self.assertFalse(ok["isError"])
        bad = self.call(s, "tools/call", {"name": "open_channel", "arguments": {"name": "nothing like it"}})["result"]
        self.assertTrue(bad["isError"])
        self.assertIn("error", self.call(s, "tools/call", {"name": "load"}))
        self.assertEqual(len(opened), 1)


if __name__ == "__main__":
    unittest.main()
