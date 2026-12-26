# Publishing: what only the owner can do

Everything here waits for an account. Nothing breaks without it: the release works as before, and each step turns on by itself once its secrets are there. Do them in this order, or stop after any of them.

Secrets go into GitHub: the repository's **Settings**, **Secrets and variables**, **Actions**, **New repository secret**. Type the name exactly as written here. Never put one in a file, an issue or a chat.

| Step | Cost | Your time | What it gives |
|---|---|---|---|
| 1. Firefox | Free | About 15 minutes | Firefox keeps the extension, one button adds it, it updates itself |
| 2. Edge | Free | About an hour, then up to 7 business days of review | One button in Edge |
| 3. Chrome | A one-time fee, 5 US dollars when last announced | About an hour, then a few days to a few weeks of review | One button in Chrome and Chromium |
| 4. Sign the Windows installer | Free with SignPath, or about 10 US dollars a month with Azure | An hour or two, then days of checks | Windows shows a name instead of "unknown publisher". The warning goes away with time, not at once |
| 5. winget | Free | About 30 minutes | `winget install` on Windows |

## 1. Firefox

1. Make an account at https://addons.mozilla.org and open https://addons.mozilla.org/developers/addon/api/key/ . Make a key.
2. Add two secrets: `AMO_API_KEY` (called JWT issuer there) and `AMO_API_SECRET` (JWT secret).
3. Run the **Release** workflow on main. The draft release now also holds `falling-fast-firefox.xpi`, signed by Mozilla, and `firefox-updates.json`. If Mozilla is slow, the job says so. Run it again later.
4. Download the `.xpi` from the draft and drag it into Firefox. It should ask you to add Falling Fast.
5. In `src/fallingfast/browser/stores.py`, set the Firefox link:
   `Store(link="https://github.com/ahinks/falling-fast/releases/latest/download/falling-fast-firefox.xpi")`
6. Run **Release** again, so the app has the button, and publish the draft.

**Unsure:** whether Firefox offers to add a file from GitHub with one click, or only downloads it. Try the link right after you publish. If it only downloads, the file still works when it is dragged into Firefox. For the sure way, list the add-on publicly at addons.mozilla.org and put that page in as the link.

## 2. Edge

1. Sign up at https://partner.microsoft.com/dashboard/microsoftedge/public/login with a Microsoft account. Pick an individual account, which is checked faster than a company.
2. Pack the extension: `python3 clients/browser/build.py`. Make a new extension there and upload `clients/browser/dist/falling-fast-chrome.zip` (the file is the same for Edge). Do not submit it yet.
3. Fill in the pages with the text and pictures in [`clients/browser/store`](../clients/browser/store): `listing.md`, `permissions.md`, and the link to `privacy.md`.
4. Copy the **CRX ID** (32 letters) into `src/fallingfast/browser/stores.py`: `"Edge": Store(id="...")`. Release the app with it. Without this the reviewer's browser cannot reach the app.
5. Submit it. After it is approved, add the link of its store page beside the id. The button appears with the next release.
6. For later versions, open **Publish API** there, press **Enable** beside the new experience, make a key and add three secrets: `EDGE_CLIENT_ID`, `EDGE_API_KEY` and `EDGE_PRODUCT_ID` (the product's id, not the CRX ID). The **Stores** workflow then sends each published release. The key has an end date. Put it in your calendar.

## 3. Chrome

1. Register at https://chrome.google.com/webstore/devconsole with a Google account that has 2-step verification. The e-mail address of the account cannot be changed later. The fee is paid here.
2. Upload the same zip as a new item, and fill in the pages from the same folder. Do not submit it yet.
3. Copy the item's id (32 letters) into `src/fallingfast/browser/stores.py`: `"Chrome": Store(id="...")`, and release the app with it.
4. Submit it. Expect questions about `debugger` and access to all sites: the answers are in `permissions.md`. After it is approved, add the link of its store page.
5. For later versions, make a service account in Google Cloud with the Chrome Web Store API turned on. Add its address in the store's dashboard under **Account**. Add three secrets: `CHROME_SERVICE_ACCOUNT` (the whole JSON key file), `CHROME_PUBLISHER_ID` and `CHROME_EXTENSION_ID`.

**Unsure:** whether Chrome accepts it at the first try. It needs strong permissions, so the review can take long.

## 4. Sign the Windows installer

Pick one. A signature shows who made the installer. The SmartScreen warning can stay until enough people have installed it, with either one.

**SignPath Foundation, free, for open source**

1. Read https://signpath.org/terms and apply at https://signpath.org/apply . They want a project that has releases already, two-step sign-in for everyone who can release, and a short "Code signing policy" on the project's page. Text for it:
   > Free code signing provided by SignPath.io, certificate by SignPath Foundation. The owner of this repository approves every release by hand. What the program sends, and to whom, is in "What leaves your computer".
2. In SignPath, make the project `falling-fast` with GitHub.com as its trusted build system, the signing policy `release-signing`, and the artifact configuration `msi` with the text of [`signpath.xml`](../clients/windows/packaging/signpath.xml).
3. Add two secrets: `SIGNPATH_API_TOKEN` and `SIGNPATH_ORGANIZATION_ID`.
4. Run **Release**. It waits up to 5 hours for you to press approve in SignPath.

**Azure Artifact Signing, about 10 US dollars a month**

For a person this works only in the US and Canada. Companies in some more places can use it too. The installer shows your own legal name.

1. Follow https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart : a paid Azure subscription, a signing account (Basic), the identity check, and a **Public Trust** certificate profile.
2. Make an app registration in Microsoft Entra. Give it a federated credential for GitHub Actions: this repository, entity type **Branch**, `main`. There is no password to store. Give the app the role **Artifact Signing Certificate Profile Signer** on the signing account.
3. Add six secrets: `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID`, `AZURE_SIGNING_ENDPOINT` (such as `https://eus.codesigning.azure.net/`), `AZURE_SIGNING_ACCOUNT` and `AZURE_SIGNING_PROFILE`.
4. Run **Release** on main.

If both are set up, Azure is used. The job fails, and makes no draft, if the installer or our two programs in it are not signed. **Not tried yet:** neither one could be tested without an account, so expect to fix a small thing the first time.

## 5. winget

After a release is published, on Windows:

```powershell
winget install wingetcreate
wingetcreate new https://github.com/ahinks/falling-fast/releases/download/v2.0.0/FallingFast-windows-x64.msi
```

Use the link of the newest version. It asks a few questions and sends a request to Microsoft's list, where a person looks at it. Their rules do not ask for a signature. **Unsure:** a virus scanner there may still dislike an unsigned installer, so do step 4 first if it is refused.

## Later, if it is worth it

- **Microsoft Store.** An app from the Store never shows the SmartScreen warning, and Microsoft signs it. It needs another package format (MSIX), which we do not build yet.
- **Even less to press in Chrome and Edge.** After the button, the browser can offer the extension by itself, with a question to turn it on. It is built and off (`registry` in `stores.py`). Google and Microsoft describe this for all users of a computer. We would do it for one user, which works in Chromium's code but is in neither guide. Try it on one computer before you turn it on.
