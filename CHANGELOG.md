# Changelog

All notable changes to Lurt are listed here, newest first.

## [1.8.3] - 2026-12-25

### Changed

- Ruffle now rides in as an unpacked WebView2 extension instead of a self-hosted script injected over Lurt's own scheme. The bundled Ruffle core is extracted to the profile's `extensions` folder at startup and side-loaded through the WebView2 profile; the extension injects the emulator before the page's own scripts run, so a page CSP no longer stands in the way of the engine.
- The 4399 fallback that swaps the game frame for a "Flash unsupported" notice is suppressed from the extension side.

## [1.8.2] - 2026-12-25

### Fixed

- **Ruffle never actually loaded.** The document-start script assigned the player config with `Object.assign(undefined, …)`, which throws before the `<script>` tag is created, so the engine was fetched on neither the main frame nor subframes — the Flash embed stayed as the browser's missing-plugin placeholder. The config is now built safely, and `favorFlash: false` makes Ruffle polyfill even when a legacy Flash plugin appears to be present.
- The vanilla WebAssembly fallback module ships in the binary as well, so a browser that lacks the WASM extensions the standard build needs still falls back to the working module instead of failing.

## [1.8.1] - 2026-12-25

### Fixed

- Legacy Flash sites that gate the game behind their own capability checks no longer swap the game frame for a "no Flash" notice. The document-start shim now also strips the Edge/Edg token from the UA string, exposes a `Shockwave Flash` plugin and its mime type, and gives `<embed>`/`<object>` a `checkflash()` method, so the old detection passes before Ruffle takes over the real embed.

## [1.8.0] - 2026-12-25

### Added

- **Flash content runs again, through Ruffle.** The self-hosted Ruffle player (v0.8.0, MIT/Apache-2.0) rides in Lurt: `ruffle.js` and its WebAssembly core are served from Lurt's own scheme, and a document-start script loads the player onto web pages, where it replaces whatever Flash embed the page already has — `<embed>`, `<object>`, or a `.swf` iframe. Autoplay is on and the splash screen is hidden. The toggle is in Settings → Browsing → Plugins, on by default; switching it off reloads open tabs, and a switched-off tab never asks for the engine.
- The player's licenses ship next to its files in `assets/ruffle/`.

### Notes

- The 14 MB WebAssembly core is bundled in the executable, so the exe grows accordingly; it is the emulator itself, not Lurt's own code.
- Pages with a strict Content Security Policy that does not allow scripts from our origin may block the injected player. Old Flash-era sites almost never have one.

## [1.7.9] - 2026-12-22

### Fixed

- **Sites whose prose runs to about fifty characters a paragraph read again.** The detector judged paragraph length by a Latin yardstick: it wanted sixty characters, and a Chinese chapter that sets its paragraphs at fifty-two came back at three points against a needed four. The length that reads like prose now depends on the script the page is written in: forty characters and up in Chinese, Japanese or Korean, sixty elsewhere.
- **"book_9887950" is a chapter, not a word.** The address test used word boundaries, and an underscore counts as part of a word, so every chapter on such sites missed the point it should have earned. The test is a plain substring now, and knows a few more words: novel, txt.
- **A chapter's own paragraphs are no longer counted as a column of short rows.** That penalty was meant for feeds and message lists; it now skips paragraphs, lists and pictures, and only looks at what else the box holds.
- **Navigation that sits inside the article is dropped.** A block of links ("more like this", a book list at the foot of a chapter) is removed when it is mostly links, and a block named for a widget is removed at any size when it is mostly links rather than only when it is small.

## [1.7.8] - 2026-12-22

### Changed

- **The article test is looser about how prose is laid out.** It now takes four paragraphs of moderate length, or six lines broken by the box itself, or one long unbroken run of text, where before it wanted five fuller paragraphs or nothing; the text needed afterwards drops from 400 characters to 150, and a page may hold a few more links. Chapter pages are the reason: prose on those pages comes as a wall of text, as `<br>`-separated lines, or as paragraphs, and all three now count.
- The test for what makes a page an application is unchanged, so a chat still stays out.

## [1.7.7] - 2026-12-22

### Fixed

- **Chapter pages read as articles again.** Plenty of prose is not in `<p>` tags: a novel chapter or an older page writes its paragraphs in one box, broken by `<br>`. The detector counted only paragraphs, so those pages came back as "not an article". Lines broken by the box itself now count as blocks, a box of them counts as prose, and the cleaned text is accepted the same way. Line breaks are also no longer mistaken for a column of short rows, which had taken two points off every chapter page.

## [1.7.6] - 2026-12-21

### Changed

- **The simplified view now decides what an article is before it opens anything.** One rule — the box with the most text — called a chat log an article, so a conversation in 豆包 could be opened as one. Three checks now run on a click: the candidate body is scored for the shape of prose and for what an article never carries (action buttons on every paragraph, stamps, avatars, a column of short rows); the page as a whole is scored for the marks of an application (a composer, live regions, control chrome, a scrolling view inside an app shell); and the cleaned text must be mostly prose, not mostly links. A page that names its own article — `article`, `articleBody`, `og:type=article`, Article in JSON-LD — skips the second check, so a 公众号 piece or a published Notion page still reads.
- The message on a page that fails those checks is now just "This page is not an article" / 「该页面非文章页」, rather than a sentence about missing text.

## [1.7.5] - 2026-12-21

### Changed

- **The simplified view is for articles, and only articles.** A page is read for one body of prose — marked up as an article, or one box carrying the most paragraph text by a wide margin — and that is what the view opens. Every other page stays exactly where it is and says there is nothing to keep, instead of being rebuilt as a copy of itself.

### Removed

- The video and whole-page branches of the simplified view: carrying a player over by address, framing a site's own embed, and the fallback that copied a page as it stood. `reader_focus.js` goes with them — hiding everything but a player that cannot move was the last resort of the old design, and it saved no memory.

## [1.7.4] - 2026-12-21

### Fixed

- **The tracker panel hangs off the tracker button again.** Moving the button next to Reload had left its panel pinned to the right-hand end of the address bar, a window away from the thing that opened it.

## [1.7.3] - 2026-12-21

### Changed

- **One line per script in the scripts panel.** The description is gone from the rows: a name, its version and its own switch are all a row carries now, so a script that lists twenty sites no longer pushes the ones below it out of reach.

## [1.7.2] - 2026-12-21

### Changed

- **The scripts button opens a panel of its own, not Settings.** It drops down under the address bar the way the tracker's panel does: one row per script with its own switch, an edit button, and any menu commands that script registered — so a page can be fixed without leaving it. New, Add, Folder and Run again sit along the foot. Settings still lists the same scripts; this is just the way in that stays on the page.

## [1.7.1] - 2026-12-21

### Changed

- **The tracker button sits next to Reload.** It belongs with the page — back, forward, reload, and what this page is letting through — and the panel it opens now hangs under the address bar, where there is room, instead of off the left edge of the window.
- **A user scripts button has taken its old place**, at the right end of the address bar. It carries the number of scripts that are running, greys out when scripts are off or none are installed, and opens the manager in Settings — the same list, one click from the page, where each script has its own switch and its own editor.

## [1.7.0] - 2026-12-21

### The user script layer, rebuilt against what the managers actually do

I read the ScriptCat and Tampermonkey API references and rebuilt the bridge to match them, instead of patching whichever script tripped over it this time.

- **`GM.*` now exists.** Every script written in the last few years calls `GM.getValue`, `GM.xmlHttpRequest` and the rest; only the old `GM_*` names were here before, so a modern script found none of them. Both are now present, over the same storage.
- **`@grant` decides what a script can see.** Each script runs inside a wrapper whose parameters are exactly the names it granted: it gets `GM_setValue` and not `GM_cookie`, and `@grant none` gets the page and no API at all, which is what it asks for. Two scripts on one page can no longer write into each other's storage — the old bare-names-on-`window` approach handed every script the first one's storage.
- `GM_info` carries `scriptMetaStr`, the real `@author` / `@icon` / `@homepage` / `@grant` / `@require` lists, and a `runAt` in the spelling a script expects.
- `GM_xmlhttpRequest` honours `timeout`, `responseType` (`text`, `json`, `arraybuffer`, `blob`, `document`), `nocache` and `cookie`, and fires `onloadstart`, `onprogress`, `onloadend`, `ontimeout` and `onabort`. `abort()` works.
- New: `GM_download`, `GM_cookie`, `GM_setValues` / `GM_getValues` / `GM_deleteValues`, `GM_getTabs`, `GM_closeNotification`, `GM_updateNotification`. `GM_notification` takes the whole details object and falls back to the browser's own toast when it cannot use the system's.
- `GM_openInTab` takes the options object and returns a tab that can be closed again; `active: false` really opens it in the background.
- `GM_getResourceURL` answers with a `data:` URL, and with a blob URL when asked for one. A resource that is not text is carried as bytes now, so icons and fonts come back intact.
- `@require-css` is loaded; `@run-at document-body` waits for a body; `@storageName` shares storage by name; `@resource` URLs are cached without their `#md5-…` checksum; `@match` learns `http*://` schemes, ports, and `*.cn`-style top-level domains.
- A script now runs inside a function, so a top-level `return` in a script is legal here, the way it is under a manager.

### Fixed

- A `document-start` script was handed the document before the parser had made a single node — earlier than any manager goes — so `document.documentElement` could still be null and a script that touched it on its first line died there, silently.
- `GM_info.script.version` was empty. Scripts put that version in request headers and compare it against the published one; a script that finds it empty can refuse to start, and one that sends it can be turned away by its server.
- A script whose `@require` library had not been downloaded was skipped whole: no code, no error, nothing on the page. It runs without the missing library now and says which one is missing.
- A script that throws while starting reaches a toast, once per script and message, with the first line of the error. Before, it went to a console nobody had open, which looks exactly like the script never being installed.
- The same script could reach one document twice and build its panel twice, and a page's later bundle could hide the values a script had saved.
- A page's two bundles (one at document-start, one later) used to replace each other's metadata; the second now folds into the first.

## [1.6.1] - 2026-12-21

### Fixed

- Three of the user-script functions that scripts test for before they start were missing: `GM_getTab`, `GM_saveTab` and `unsafeWindow`. A script is entitled to give up when one of them is undefined, and the online-course helper does exactly that — it puts up a dialog saying this script handler is not supported and stops — so scripts that run fine under Tampermonkey or Scriptcat refused to run at all here. All three are now there, along with the full set such scripts check for. `unsafeWindow` is the page's own window, because scripts already run in it.

### Added

- `GM_addElement`, which several scripts use instead of building an element by hand.

## [1.6.0] - 2026-12-21

### Changed

- The simplified view now answers for every page instead of only for pages with an article in them. Which of four things you get is decided per page, not per site: a page with reading matter shows the article; a video served at an address plays in Lurt's own page; a site that offers an embeddable player gets that player in a frame; and any other page is carried over whole — its markup, its stylesheets, its pictures — with every script and every listener left behind. The last one is what makes it universal: a shop, a map, a tool, a photo gallery all come out the same way they went in, minus the JavaScript that was holding them.
- A player that is fed in pieces (the short-video sites, and most sites that stream) still cannot be carried: nothing another document can open exists for it. Rather than say no, Lurt now keeps only the player and hides everything around it, in the page it is already on. That costs no memory — the page is still the page — so it is a reading aid, not a saving, and the note under the button says so. Reloading the page undoes it.
- The page kept for a tab may now be up to 12 MB instead of 3, since a carried-over page is a whole document rather than an article. Nothing goes to disk.

## [1.5.9] - 2026-12-21

### Added

- **Simplified view (Beta)**, in Settings → Performance → Reading. With it on, a book button appears in the toolbar on websites. Pressing it reads the page once and then opens its article — or one of its videos — on an address of Lurt's own, `lurt-reader.localhost`. The site's document is gone by the time the new page is drawn, so its scripts, its layout work and its decoded pictures go with it; what is left is text, pictures by address and, for a video, the site's own player in a frame.
- The reading happens in the page, which is why it works on every site without a list: the page's own script picks the article by paragraph weight, drops scripts, styles, menus and other chrome, and turns picture and link addresses absolute. Nothing is written to disk; the page waits in memory under its tab id and goes when the tab moves on.
- For video, a page that serves its video at an address is played straight in Lurt's own page. A page that feeds its player in pieces (Media Source Extensions, most short-video sites) cannot hand out a working address, so Lurt says so rather than showing a dead player. Where the site offers an embeddable player — YouTube, Bilibili, Vimeo, Twitch, 腾讯视频, 优酷 — that player is embedded instead, in the same browser session, so you stay signed in.
- The simplified page is off by default: it is a Beta, and it adds a button to the toolbar.

## [1.5.8] - 2026-12-21

### Fixed

- The start page's background took a couple of seconds to appear on every new tab, and could be missing after a restart. Three things were wrong: the page asked for the picture only when the start page came back from a web page, never on the first one of a launch; the answer was thrown away instead of kept; and Bing's was passed on as a link, so every tab waited for the network. The picture is now fetched once at launch, kept in memory for the session, and Bing's is downloaded rather than linked, so a new tab paints it at once. Nothing is written to disk.

## [1.5.7] - 2026-12-20

### Added

- A background picture for the start page. Settings → Start page → Background offers Bing's daily photo, or a picture of your own: an image address, an image API that answers with JSON naming a picture, or a file on this PC. The picture is fetched in Rust, so no cross-origin rules apply, and Bing's is remembered once a day.

### Removed

- The row of favourite tiles on the start page, and the add-favourite button under it, along with the favourites and removed-sites settings that fed them. The page is now the clock, the search box and the picture.

## [1.5.6] - 2026-12-20

### Removed

- The home button, next to reload. It was never used, and its "Home button opens" setting went with it; the start page still opens when there is no page to show.

## [1.5.5] - 2026-12-20

### Fixed

- The translator button and the bookmark star had a full toolbar gap between them, on top of the padding the icons already carry, so they read as two separate islands rather than the single pair Edge shows. The gap is cancelled between them.

## [1.5.4] - 2026-12-20

### Changed

- **The blocking and downloads panels no longer blur the page.** They used to make Rust hide the live page and stand a blurred picture in its place. They now cut their own shape out of the page view, the way the translator and volume panels already did: the page keeps running, stays sharp, and scrolling or clicking outside the panel still works.
- The translator button moved into the address bar, just left of the bookmark star, where Edge keeps it.

### Removed

- Leftovers from features that are gone: the styles of the old currency button and of the old icon-picker list in the favourite dialog, and the Windows cryptography permission the program never asked for.

## [1.5.3] - 2026-12-20

### Fixed

- **Switching the interface language back to English did nothing.** English is the text in the markup, and Chinese is written over it, so going back means putting the English back; that function was called but had never been written. The call threw inside the code that applies a setting, before the new value was sent to Rust, so the switch and every later click in that window were dropped. It is written now.

## [1.5.2] - 2026-12-20

### Changed

- Deleting a script asks first, in a small window that names it and says where it goes, instead of the arm-the-button-and-click-again trick.

### Fixed

- **Editing a `document-start` script works now, for real.** Such a script used to be baked into the script the view is born with, which cannot be changed afterwards, so only a restart of the browser ever picked up an edit; rebuilding the page did not help, and rebuilding the view (1.5.1) left the tab blank. It is now registered as its own script through WebView2 (`AddScriptToExecuteOnDocumentCreated`), which can be taken out and replaced on a live view: the page is simply reloaded and runs the new code. Turning user scripts off, or "Run again", replaces it too.

## [1.5.1] - 2026-12-20

### Fixed

- **A changed `document-start` script really does take effect now.** Its code is handed to a page through the view's start-up script, which is fixed the moment the view is made: reloading the page kept feeding it the old set, which is why only a restart of the whole browser ever worked. The covered tabs are now built again instead, and saving a file that did not change reloads nothing.
- The script window and the install prompt have their close button: the button was there but empty, so there was no way out by mouse.
- Saving is checked: the old file is kept beside the new one as `.user.js.bak` (the scripts folder is in Settings), and a file that does not read back byte for byte is put back and refused, instead of leaving a script that parses and does nothing.

## [1.5.0] - 2026-12-20

### Added

- **The script's own code, in a window**: every row in Settings has an edit button that opens the file as it is, with Tab indenting, `Ctrl+S` to save and `Esc` to leave. Saving writes it back and puts the new version to work at once, reloading the matching tabs when it runs at `document-start`.
- Delete a script from that same row: one click arms the button, a second one within three seconds removes the file.
- **New script** writes a small template with its metadata block, so a script can be written from inside Lurt instead of in an outside editor.

## [1.4.1] - 2026-12-20

### Fixed

- A newly installed `document-start` script no longer needs a restart of the browser to show up: every open tab its `@match` lines cover is reloaded at once (the editor is left alone). Scripts that run later are injected into the open tabs instead, so nothing is reloaded for them.
- `@noframes` is honoured. The initialisation script reaches every frame, so a script that asks for the top page only (night modes, overlay buttons) was otherwise running once per iframe and nesting its own effect.

## [1.4.0] - 2026-12-20

### Added

- **Installing**: a page that opens or downloads a `.user.js` (a Greasy Fork "Install this script" button, a raw GitHub link) no longer becomes a page or a file in Downloads. Lurt fetches it, shows its name, version, description and every `@match` line, and waits for Install or Cancel. Installing reloads the page, so it starts working at once.
- `@require` libraries and `@resource` files: fetched once into `mods/scripts/.requires` (keyed on the URL, so they survive restarts) and injected ahead of the script, in order. A script whose library never arrived is skipped with a console warning instead of half-running.
- `GM_getResourceText`, `GM_getResourceURL`, `GM_registerMenuCommand` (the commands appear under the script in Settings, for the page they registered on) and `GM_addValueChangeListener` (fired when another tab or another script writes the same value).

## [1.3.0] - 2026-12-20

### Added

- **User scripts**, the Tampermonkey kind: `.user.js` files in `Lurt data/mods/scripts`, each with its own `@name`, `@version`, `@match`, `@include`, `@exclude` and `@run-at document-start|document-end|document-idle`. Matching follows Tampermonkey: `*://*.example.com/*`, `*.` covers subdomains, `*` covers everything.
- The `GM_*` functions scripts call: `GM_info`, `GM_addStyle`, `GM_getValue`/`setValue`/`deleteValue`/`listValues` (kept in `mods/scripts/values.json`), `GM_xmlhttpRequest` (cross-site, done by the browser, no CORS to fight), `GM_openInTab`, `GM_notification`, `GM_log`, `GM_setClipboard`, and `unsafeWindow`.
- Settings > Extensions > User scripts lists every script with its version and first match, a switch each, and buttons to add a `.user.js`, open the folder, or run them again.

## [1.2.0] - 2026-12-20

### Removed

- Every translation service that did not work: Google's (blocked in China), Microsoft's Edge token (the endpoint is gone), XY-API, and the bring-your-own-key chat model with its API address, model and key settings. One service remains — Yandex — and the settings page is down to two switches and the target language.
- A profile that still had the old `en` default switches to "same as the interface" once, so the target really is the language you use Lurt in.

## [1.1.1] - 2026-12-20

### Fixed

- Yandex's session id is **32 lowercase hex digits**, not a UUID: with dashes Yandex answers 403 `{"code":405,"message":"Session is invalid"}`, which is what every page was hitting. The id is now made once per run and reused, a stale one is thrown away on 405 and the ask repeated with a new one, and `code` is read before the text instead of being trusted.
- Language codes lose their region on the way to Yandex: `zh-CN` and `zh-TW` both become `zh`, same as the reference implementation does.

## [1.1.0] - 2026-12-20

### Changed

- "Translate into" now starts on **Same as the interface**: switch the interface to Chinese and pages are translated into Chinese, switch it to English and they go into English. Pick a specific language instead and that choice wins. Switching either setting re-translates pages that are already translated, so the target changes on the spot.

## [1.0.9] - 2026-12-20

### Changed

- Translation asks **Yandex** first, the way its Android app does: one form to `translate.yandex.net/api/v1/tr.json/translate?id=<uuid>-0-0&srv=android` with a `text` field per string and `lang` naming only the target, answered in order. Yandex's `{code, text[], lang}` reply is read into the same shape the page expects, and the source language it reports is kept so a page already in your language is left alone.
- If Yandex refuses (its v1 endpoint answers 405 "Session is invalid" without a real app session, 410 for other service names), it is skipped for ten minutes instead of making every page wait, and XY-API, Microsoft and Google take over in that order.

## [1.0.8] - 2026-12-20

### Fixed

- **Translation actually works, for free.** It now goes through XY-API's open endpoint (`api.xygeng.cn/openapi/translate/v1`): no key, reachable from China, one text per call so eight go out at once (a page translates in a few seconds). Microsoft and Google stay behind it as backups, and Chinese punctuation comes out full-width.
- Rust Explorer is looked for at `C:\Program Files\rust-explorer\rust-explorer.exe` first, where WinRust installs it, before any other guess.

## [1.0.7] - 2026-12-20

### Added

- **A translation path that works from mainland China.** The free Microsoft endpoint is gone (it answers 404 now) and Google is blocked there, so Settings > Extensions now takes your own key: any OpenAI-compatible endpoint (DeepSeek by default, Moonshot, a local server). Both routes are tried either way, so whichever one is reachable answers.
- **Open folders with Rust Explorer.** `rust-explorer` from WinRust is picked up when it's installed (LOCALAPPDATA\Programs\WinRust, PROGRAMFILES, or on PATH); the path can also be typed in by hand. Windows Explorer is only the fallback, so the download folder, the data folder and "Show in folder" no longer hand you to Explorer.

## [1.0.6] - 2026-12-20

### Fixed

- **Translation works in mainland China again.** It was going through Google, which is blocked there. It now uses the same service Edge uses (Microsoft Translator, no key needed) and only falls back to Google when Microsoft can't be reached.
- The Chinese is finished: the dictionary was checked against every string the UI contains instead of being written by hand, so the "Your data" descriptions, the settings backup buttons, the Open with state, the delete confirmation, history ranges, downloads and the about page are covered.
- The native side speaks Chinese too: download failure reasons ("Not enough disk space", "The site refused the download"…), toasts like "Bookmarked" or "Blocked report.pdf: .pdf downloads are turned off", and the whole PDF editor page, which now opens with ?lang=zh and translates its own toolbar, tooltips and messages.
- The translate bubble on the page is in Chinese as well ("翻译成中文" / "显示原文" / "正在翻译…").

## [1.0.4] - 2026-12-20

### Changed

- **The profile lives next to the exe**, in a `Lurt data` folder: settings, history, bookmarks, session, mods and the WebView2 cache all stay with the copy you run, nothing is written to the system drive behind your back. Read-only spots (Program Files, the Store package) still fall back to `%APPDATA%`, and `LURT_DATA` still overrides. A first run in a new folder copies an existing `%APPDATA%\Lurt` profile over, minus the WebView cache.

### Fixed

- Translation coverage: panels, downloads, the blocker and translator popovers, privacy levels, filter-list descriptions, download states, and the sentences that count things (bookmarks, `N history entries`, deleted-after-N-days) now have Chinese.

## [1.0.3] - 2026-12-20

### Fixed

- Switching settings pages in 中文 no longer flashes English first: the translation runs synchronously in the mutation callback, before the frame is painted, for the nodes that were just added rather than the whole window.
- Placeholders and tooltips on inputs are translated too (they were skipped with the field's content).

## [1.0.2] - 2026-12-20

### Added

- **Language: English and 中文.** Settings > Language. The whole chrome is translated in place: settings, panels, menus, dialogs, tooltips, placeholders and the date, plus the messages that come from the Rust side. Chinese settings search works too.

### Removed

- The Window opacity slider (Settings > Appearance > Glass). It faded the entire window, pages included, which only ever made the browser harder to read.

### Changed

- The Edge theme asks Windows for no backdrop at all, so no blur is computed behind a skin that is opaque anyway.

## [1.0.1] - 2026-12-20

### Changed

- **The Edge theme is Edge's layout, not a repaint.** The tab strip is a 40px band on #202020, the toolbar a 44px #2B2B2B band under it, the active tab is #2B2B2B with square bottom corners and flows into the toolbar. Tabs, buttons and the address bar are flush rectangles with 8px corners; no floating pills, gaps, shadows or blur.
- The page area is flush to the window edges in the Edge theme, with no 8px inset and no rounded card.
- The start page drops its accent glow: #202020 with a flat boxed search field.
- Panels, menus and dialogs are solid #2B2B2B with a hairline border instead of glass.
- The start-up skeleton follows the same flat bands, so there is no colour jump when the UI paints.

## [1.0.0] - 2026-12-20

Trimmed to what this browser is for, with an Edge look on by default.

### Added

- **Edge theme**, the default: flat #202020 window, #2B2B2B toolbar and address bar, #3B3B3B active tab, #4CC2FF accent. Pick it under Settings > Appearance > Mode; System, Light and Dark stay.

### Removed

- Auto update (GitHub check, background download, exe swap) and the "What's new" window.
- Google account: the toolbar button and its card, the start page's Google row (apps grid, account switcher), signing out, and the offer to import after signing in.
- Google Takeout import and the bookmark `.html` file importer.
- The YouTube ad blocker and the currency converter.
- Making Lurt the default browser or the .pdf handler. "Open with" for .htm/.html/.shtml/.xhtml/.svg/.url stays, under Settings > Browsing.
- The custom keyboard shortcut list in Settings.
- Microsoft Store (MSIX) packaging and the npm package.

### Changed

- Settings sections and copy no longer mention Google accounts, updates or Stores. "Account" is now "Your data": what is stored on this PC, settings backup, delete everything.

## [Unreleased]

### Added
### Changed
### Fixed

## [0.8.15] - 2026-11-30

### Added

- **Updates**: Lurt checks GitHub for a newer version at each start and asks to install it. Nothing shows when you are up to date.

## [0.8.14] - 2026-11-30

### Added

- **Start page**: Gmail, Images, the Google apps grid and your account switcher at the top right. Other signed-in accounts can be clicked to open Google as them.

### Fixed

- Profile pictures with a transparent background no longer show a coloured circle behind them.

## [0.8.13] - 2026-11-30

### Added

- **Settings → Browsing → In private windows**: the search engine private tabs use.

### Changed

- Private tabs search with DuckDuckGo unless you choose otherwise.
## [0.8.12] - 2026-11-29

### Added

- Drag a tab out of the strip to give it its own window, or drop it on another window's strip to move it there. The page keeps running as it was. A preview follows the pointer and says where the tab will land.
- **Settings → Extensions**: a YouTube ad blocker (on), a currency converter (off) and a page translator (off).
- **New private window** in the account menu.
- Translator and currency converter buttons beside the shield: faded when off, lit while working on the page, with the number of converted prices. The converter's button shows only on pages with prices. Each opens a small menu: translate or show the original, pick the language or currency, switch off for this page or this site, or altogether. Choices are saved.

### Changed

- With several windows open, closing one closes only that window. After a crash or shutdown, the tabs of all windows come back in one window.
- Dragging a window's only tab moves the window.
- Private browsing opens in its own window, with none of your normal windows' tabs. It is grey and shows nothing of yours: no Google account, bookmarks bar, favourites, bookmark star or suggestions from your history.

## [0.8.11] - 2026-11-29

### Added

- Lurt can be your default browser: **Settings → Browsing → Make default** lists it in Windows and opens the Default apps page, where you pick it. It can open web links and HTML, PDF and SVG files.
- Lurt can be your PDF viewer, with its own entry and status under **Settings → Browsing**.
- Draw on PDFs: press **Edit** in the PDF viewer's toolbar for a pen, highlighter, text, eraser, colors, sizes and undo. **Save a copy** writes your marks into a new PDF; the original stays as it was.
- Web shortcut files (`.url` from Windows, `.webloc` from a Mac) open the website saved in them.
- Opening a link or file while Lurt is running adds a tab to the open window instead of starting a second copy.

### Changed

- `Lurt.exe` is about 8 MB, up from about 7 MB, with the PDF editor built in.

### Fixed

- Keyboard shortcuts such as Ctrl+T and Ctrl+W work on local files and PDFs.

## [0.8.10] - 2026-11-29

### Fixed

- Cloudflare's "Performing security verification" page no longer loads forever on sites such as unmatched.gg. With "Fewer processes" on, Cloudflare's check now keeps its own process.

## [0.8.9] - 2026-11-27

### Added

- Drag the favourites on the start page to reorder them. Moving a most-visited site makes it a favourite, so it stays where you put it.

### Changed

- The program file is now `Lurt.exe`, with a capital L.
- The tab volume mixer opens over the live page, which no longer blurs or freezes.

### Fixed

- Tabs with a website in them can be dragged to reorder, not only empty ones. A tab is now selected when you release the mouse button.
- Discord and other sites that only give their icon to their own pages now show it: Lurt takes the icon from the page itself. It appears after you open the site once.

## [0.8.8] - 2026-11-27

### Added

- Tab volume: a speaker on tabs that make sound (click to mute), and a toolbar mixer with a volume slider and mute for each of them, on top of the site's own volume.

### Fixed

- Sites like Discord showed a colored letter instead of their icon on the bookmarks bar, on restored or sleeping tabs, and in history, suggestions and the favourites list.

## [0.8.7] - 2026-11-27

### Added

- Page zoom: Ctrl + scroll (also Ctrl + / -, Ctrl 0 and touchpad pinch) zooms websites, and Settings > Appearance > Page zoom shows and sets it. One zoom level for all sites, remembered between launches.
- MIT license, a privacy policy and a code signing policy.
- Microsoft Store packaging (`packaging/msix.ps1`, see `packaging/STORE.md`); the release workflow builds the package once the Store identity is set.

## [0.8.6] - 2026-11-27

### Added

- Drag tabs along the strip to reorder them. The order is kept between launches.

### Changed

- The start page's search box is now a real search box: you type in it, with suggestions under it, instead of being sent to the address bar.
- The add favourite button is a smaller round button centered under the favourites, with a hover effect.
- Favourites are centered on the start page, also when there are only a few.

### Fixed

- lurt.exe now carries its name, publisher, description and version (right-click > Properties > Details). Without them it looked anonymous to Windows and antivirus scanners. It is still unsigned.

## [0.8.5] - 2026-11-27

### Added

- Borderless liquid-glass window (blur, acrylic or mica backdrop) with dark, light and system themes, accent colors, roundness and a compact layout.
- The blur behind the window is tinted dark in dark mode and light in light mode, so low background opacity shows the desktop without washing the UI out to gray.
- Background opacity and window opacity (fades the whole window, websites included) sliders. Window opacity previews live while you drag.
- Google account button at the top right. It shows the account you're signed in to Google with in Lurt (photo or initial), and opens a card with Manage your Google Account, Switch account, Add another account and Sign out. When you're not signed in it offers Sign in to Google. It updates after you sign in or out on a Google page.
- Account section in Settings: your Google account with the same actions, what Lurt saves on this PC (settings, bookmark, folder and history counts, cookies and sign-ins, database size and folder), and a Lurt profile backup that saves your settings to a file and loads them back. Loading only applies settings Lurt knows and refuses files without any.
- Downloads: a downloads button next to the shield, with a progress ring (and a count when several run) and a little bounce when a download starts. Its panel lists your downloads with size, speed and time left, and lets you pause, resume, cancel, open a file, show it in its folder, try a failed one again, remove it from the list or clear the list, and open the Downloads folder. Downloads no longer navigate away from the page or show the engine's own pop-up. The list is kept between launches (not for private tabs), and files that were moved or deleted show as such.
- Choose where a bookmark goes: the star (or Ctrl+D) saves the page and opens a card under it to rename it, pick its folder from the whole folder tree, or make a new folder right there, and Remove. On a bookmarked page the star opens the same card to edit it. New bookmarks go to the folder you used last.
- Bookmark folder menus no longer cover the add or edit window or the right-click menu (Edit, Copy link, Delete) of a bookmark inside a folder.
- Releases: a draft GitHub release with lurt.exe is made automatically for each new version in Cargo.toml when main is pushed (or for a pushed version tag), with notes from .github/release-notes or the CHANGELOG. The README has a Download for Windows button.
- A Downloads page (Show all downloads at the bottom of the downloads panel, Ctrl+J, or Settings > Downloads), like chrome://downloads: every download grouped by day, with search, the link it came from, open, show in folder, retry and remove, Open folder and Clear list. Its Download settings tab sets the download folder (with a Windows folder picker), Ask where to save each file, and rules per file type: allow, ask where to save, open when finished, or block (with a one-click "Block programs and scripts"). Blocked downloads show in the list with the reason.
- A full Privacy & trackers settings page:
  - Protection levels: Standard (ads, trackers and malware blocked, sites work as usual) or Strict (every list, strict tracking prevention, fingerprint and IP protection). Changing anything below shows Custom.
  - Pick your filter lists: EasyList, EasyPrivacy, Peter Lowe's, uBlock filters, Malware & scams, Cookie banners, Annoyances and Crypto miners. The engine rebuilds when you change them.
  - Clean links: utm_, fbclid, gclid and other tracking tags are removed from addresses before they load, plus share trackers like YouTube's si.
  - Global Privacy Control and Do Not Track are sent with every request.
  - Link-click pings (hyperlink auditing) are blocked.
  - Resist fingerprinting (in Strict): sites see a generic graphics card, 4 cores and 8 GB, and canvas and audio reads get invisible noise that is different for every site.
  - HTTPS upgrades: http:// sites load over HTTPS, falling back to HTTP for sites that don't support it.
  - Secure DNS through Cloudflare, Quad9, Mullvad or Google.
  - WebRTC IP protection, so calls don't reveal local addresses or get around a VPN.
  - Site permissions: always block location, camera, microphone or notifications, or keep asking.
  - Private tabs (Ctrl+Shift+N, or right-click the + button): their own cookies, gone when the last private tab closes, no history, not restored or reopened. Links they open stay private. They have a purple tint and a banner on their start page. You can also choose to always open private tabs.
  - Delete history, or cookies, site data and cache, when Lurt closes.
- "Clear cookies & cache" no longer also deletes saved passwords and autofill.
- Favourites and bookmarks show the right icon for sites that don't have a /favicon.ico, like Discord. Lurt remembers the icon a page declares, or reads it from the site's homepage.
- The loading screen takes on the site's colors: the background is tinted with the color of the site's logo (YouTube red, Twitch purple…) and breathes while the page loads, the spinner ring follows it, and the text is just the site's name ("Youtube", "Twitch") instead of "Waking up youtube.com". Well-known sites have their brand color built in; for others Lurt picks the strongest color of the site's icon.
- Fewer processes (Settings > Performance, on by default): embedded frames from other sites, like ads, payment and video embeds, share their page's process instead of getting one each. With YouTube, Twitch and The Verge open this went from 35 engine processes and 2.3 GB to 10 processes and 1.2 GB. Turn it off for stricter isolation between sites; it applies after a restart.
- Importing a Chrome profile also brings the shortcuts from its new tab page in as start page favourites (skipping ones you already have).
- Importing from Chrome also reads `AccountBookmarks`, where newer Chrome keeps the bookmarks of a Google account that is signed in without full sync. Those bookmarks were missed before.
- Bring your data in after signing in: the first time a Google account shows up, Lurt offers to import bookmarks and history from the browser profile on this PC signed in with the same account (other profiles are listed too). Google doesn't let other browsers download Chrome Sync, so this copies from the local profile; a Google Takeout export still works from Settings > Your data.
- Delete all browser data, in Settings > Account and Privacy: history, bookmarks and folders, saved passwords and autofill, cookies, sign-ins, cache and site data, settings, start page favourites and open tabs. If you're signed in to Google it signs you out first, and you type "delete" to confirm. Files in the mods folder stay.
- The startup skeleton matches the interface 1:1: four toolbar buttons, the window buttons, the restored tabs, the bookmarks bar with your bookmarks, and the start page clock, search pill and tiles in their real positions. Sizes that depend on your data (tile labels, bookmarks, the clock) are measured while Lurt runs and saved to `skeleton.json` for the next launch.
- Lurt logo: two clear-glass bars crossing into an L, used as the app, window and taskbar icon and on the About page.
- Maximizing keeps the same glass color as a normal window. Windows 10 paints the blur of a truly maximized window with a light gray fill, so Lurt maximizes by filling the screen's work area itself (button, double-click, Win+Up and dragging to the top all work, and dragging the toolbar restores it).
- The Google account button sees the account you signed in with. Lurt asked Google for the account list with a GET, which Google refuses (it wants a POST, like Chrome sends), and read the list with the wrong fields, so it kept saying "Sign in" and sent you to your Google Account page instead.
- After Delete all browser data, the start page favourites disappear right away instead of showing the old tiles until Lurt restarts.
- Right-clicking the bookmarks bar works while a website is open. The menu used to close as soon as it opened, because swapping the page for its snapshot moves keyboard focus for a moment, and a redraw of the bar in between could make the click miss.
- After a maximize, restore or resize, the window is re-presented once resizing settles, so the Windows 10 blur covers the whole window instead of leaving a gray rectangle at the old size.
- Native startup skeleton that appears in about 30 ms while WebView2 starts.
- Waking a sleeping tab shows a blurred picture of how you left it (or a soft accent glow) with a spinning glass ring around the site's icon, instead of a white flash.
- Tabs that share one engine process, open lazily, and sleep when idle.
- Address bar with bookmark and history suggestions over a blurred snapshot of the page.
- Ad and tracker blocking (EasyList, EasyPrivacy, Peter Lowe's list) plus WebView2 tracking prevention.
- Settings window: a centered glass window over a blurred view of the browser, with sections for Appearance, Start page, Bookmarks, Browsing, Privacy & trackers, Your data, Performance, Mods and About. Open it with the gear button or Ctrl+,.
- Settings search: find any setting by name, description or option (Ctrl+F while Settings is open); picking a result jumps to it and highlights it.
- Trackers tab in the side panel (next to Bookmarks and History): blocking switches, what was blocked on the page, paused sites and tracking prevention.
- Start page favourites: add your own sites with the + tile, and right-click any tile to open, pin, edit or remove it. Removed sites can be brought back in Settings → Start page.
- Shield popover: click the blocked count to turn blocking off or on for the site and see which domains were blocked and what kind of requests.
- Bookmarks bar under the toolbar: bookmarks and folders in your own order, folders open as menus with cascading subfolders, a » menu for what doesn't fit, drag to reorder or into folders, drop links onto it, and right-click to open, edit, rename, add folders or delete. Show it always, only on the start page, or hide it (Ctrl+Shift+B).
- Imported bookmarks keep their folders: Chrome's bookmarks bar lands on Lurt's bar, and "Other bookmarks" and "Mobile bookmarks" become folders on it.
- History management: select pages to delete (click the icons, Shift+click for a range), clear the last hour, day, week, four weeks or everything, and delete old history automatically after a day, a week, a month, three months, a year or a custom number of days.
- Open local files: type or paste a path like `C:\Users\me\file.pdf` (quotes from "Copy as path" are fine) to open images, PDFs, HTML and other files in the browser.
- The side panel (bookmarks, history, trackers) closes when you click anywhere else, the page included.
- Bookmarks, history and session restore.
- Import of bookmarks and history from Chromium browsers on the PC and from Google Takeout files.
- Password saving and form autofill settings.
- UI and per-site CSS/JS mods.
- Google as the default search engine.

[Unreleased]: https://github.com/ladroxd/Lurt/compare/v0.8.5...HEAD
[0.8.5]: https://github.com/ladroxd/Lurt/releases/tag/v0.8.5
