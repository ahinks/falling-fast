# Why it needs each permission

Text to paste into the privacy page of the Chrome and Edge stores.

## Single purpose

> Falling Fast does the browser task you type, in tabs of its own: it opens pages, reads them, clicks and types, and shows you what it does.

## Permissions

| Permission | Reason |
|---|---|
| `debugger` | Clicks, types and takes pictures in the tabs of a task, as a person's mouse and keyboard would. Many sites ignore clicks made by a script. It attaches only while a task runs, only to the tabs of that task, and the browser shows a bar the whole time. |
| `nativeMessaging` | Talks to the Falling Fast app on the same computer. The app holds the user's settings and asks the AI model what to do next. The extension talks to nothing else. |
| `scripting` | Reads the text and the controls of a page in the tabs of a task, and blacks out password and card fields before a picture is taken. |
| `tabs` | Opens and closes the tabs of a task, knows their addresses, and lists the user's open tabs so that they can hand one over. |
| `tabGroups` | Puts the tabs of a task in a group of their own, so the user can tell them from theirs. |
| `webNavigation` | Sees which tab a new tab came from, so that a tab opened by a task joins the task and a tab the user opens stays theirs. |
| `sidePanel` | Shows the panel where the user types a task, watches it, answers questions and stops it. |
| `storage` | Keeps the user's switches, the sites it must never touch and that the user agreed to the notice. The tasks shown in the panel are kept until the browser closes. |
| `alarms` | Looks once a minute whether the app is running, so that a task from the app can start with the panel closed. |
| Host permissions (all sites) | The user can ask for a task on any site, and the extension cannot know which beforehand. It touches only the tabs it opened and those the user handed over, and never the sites on the user's list. |

## Remote code

> No. All code is in the package. The AI model answers with short text commands from a fixed list (such as press, type or open), and code in the package carries them out.

## Data

Tick these in both stores:

| Data | Why |
|---|---|
| Website content | Text and pictures of the pages in the tabs of a task go to the AI model the user set up |
| Web history (web browsing activity) | The addresses and titles of those tabs go with them |
| Personal communications, and other kinds of personal data, if the form asks what pages may hold | A page the user picks can hold anything, such as a mail |

Do not tick passwords or payment details as something it collects on purpose: it does not read those fields. If the form asks what could be in a page by chance, say that a page's text can hold them.

The three promises (no sale, no use for anything else, no use for credit) are true today.
