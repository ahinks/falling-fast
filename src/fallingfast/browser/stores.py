"""Where the extension is in the browsers' stores. Fill this in once it is
there (docs/publishing.md); nothing else has to change.

With a link here the tray and `fallingfast browser install` offer one button
that opens it. Without one they show the steps to load the extension by hand.
"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class Store:
    # The page the button opens. Firefox: the signed file itself will do.
    link: str = ""
    # Chrome and Edge: the 32 letters at the end of the store's address. A store
    # may give an id of its own, so the bridge lets it in beside ours. Firefox
    # keeps the id in the manifest: leave this empty there. Fill it in before the
    # link: the store shows it with the first draft, and whoever reviews the
    # extension needs a Falling Fast that knows it.
    id: str = ""
    # Windows, Chrome and Edge: the button also asks the browser itself to offer
    # the extension, through the registry. Try it on one computer before you
    # turn it on here.
    registry: bool = False


STORES = {
    "Chrome": Store(),  # Chromium too
    "Edge": Store(),
    "Firefox": Store(),
}

# Where each browser gets an extension named in the registry. Both take store
# extensions only.
UPDATE_URL = {
    "Chrome": "https://clients2.google.com/service/update2/crx",
    "Edge": "https://edge.microsoft.com/extensionwebstorebase/v1/crx",
}
