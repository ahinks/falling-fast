# Privacy: Falling Fast in your browser

This is about the Falling Fast browser extension and what the Falling Fast app does with what the extension reads. We, the makers, get none of it. There is no telemetry, no tracking, no ads and no account with us.

## What it reads

Only in the tabs it opens for your task and the tabs you hand over:

- the text and the controls of the page, its address and its title
- pictures of the page
- what you type in the side panel

It lists your other open tabs in the panel, so that you can hand one over. That list stays in the panel.

It does not read password, card or one-time code fields, and it blacks them out in pictures. If a page shows such a thing as ordinary text, it can be read like the rest of the page.

## Where it goes

The extension gives it to the Falling Fast app on your computer, and to nobody else. To do your task, the app sends it to:

| Who | When |
|---|---|
| The AI model you picked | Always. With a model on your own computer, it stays there |
| OpenAI | Only if you saved an OpenAI key: a picture and the next action, to check if the action is risky. You can turn this off in Settings with **Check for risk on this computer only** |
| The model you chose to take over when yours is stuck | Only for the tasks it takes over |

Each of these services has its own privacy policy. It says what they do with what they get.

The extension asks you to agree before it reads anything. In Firefox, the browser asks when you add it.

## What is kept

- In the browser: your switches, the sites it must never touch, and that you agreed. The conversation in the panel and the titles of its tabs are kept until you close the browser.
- On your computer: requests you told it to keep, in `~/.fallingfast/learned.json`. They hold your request, the site and the steps with the names of the buttons and fields. No other text of the page and no pictures.
- Logs are off. If you turn them on for the app, they are files on your computer.

We cannot see any of this, so we cannot sell it or give it away.

## What you can do

- Stop a task at any time, or list sites it must never touch.
- Change or remove a kept request under **What it learned** in the panel.
- Remove the extension. The browser then deletes what the extension kept. Delete `~/.fallingfast` to remove what the app kept.

## Limited use

The use of information the extension receives follows the [Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/user-data-faq), including the Limited Use requirements. It is used only to do the task you asked for.

## Questions

Open an issue at https://github.com/ahinks/falling-fast/issues. If we change this page, its history on GitHub shows how.
