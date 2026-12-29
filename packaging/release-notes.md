<!-- Release notes template: the release workflow fills in the version and adds the checksums.
     Add this release's highlights below before publishing the draft. -->
**Meshgrove @VERSION@**, a fast, native gallery for 3D-print files on Linux, Windows and macOS.
Video, screenshots and every download at a glance: [meshgrove.redneck-design.de](https://meshgrove.redneck-design.de)

![Meshgrove](https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-hero.png)

## Highlights

**G-code in 3D, layer by layer** (new in 0.17)

- Selected G-code shows its toolpaths in the 3D viewer: in the side pane, the large preview and the model window. Each line has its filament's colour, the nozzle's width and the layer's height.
- A slider at the right edge shows the print up to a layer, with that layer lit up and its number and height beside the knob. Drag it, click it or turn the wheel on it; after a click, ↑/↓ go one layer, Page Up/Down ten, Home and End to the first and the top.
- Big files follow the slider at once, because the graphics card draws every line as one small box and the slider only says how many. On Linux with a GeForce RTX 3070 Ti, a 24 MB file from OrcaSlicer (700,000 lines) was read and ready to show in 0.16 s, a 150 MB file (six million lines) in 1.0 s.
- Sliced projects of Bambu Studio and OrcaSlicer (`.gcode.3mf`) count as G-code now: print time, filament and cost of all plates added up, slicer and printer, and the warning when they were sliced for another printer. The tile shows the slicer's picture of the plate, and in the viewer each plate shows its toolpaths. Meshgrove reads such files in your library once more on the first start.
- A double-click on G-code opens its model window, as for models. G-code tiles draw each line in its filament's colour, so a print with a colour change shows both.
- A file whose slicer marks its layers but writes no count of them shows the counted layers.

**The print bed in the viewer** (new in 0.17)

- *View → Print bed* (or B) puts your printer's bed under the model at true scale: the first printer from *Settings → Printers* the model fits on, centred as a slicer places it, turned when the model only fits turned, with red edges where it sticks out. The grid has a line every 10 mm and a stronger one every 50 mm. The button in the bottom left corner switches the printer, and *Build volume* adds the printer's space as a faint box.
- Keys 0–6 show the standard views as in the slicers: 0 angled, 1 top, 2 bottom, 3 front, 4 back, 5 left, 6 right (also on the number pad).
- An axis compass in the top right corner of larger views: a click on an axis shows the model from that side, the house goes back to the angled view.
- Meshgrove remembers both. The bed starts off, the compass on.

**Smaller things** (new in 0.17)

- Ctrl+Z takes back the newest change in the history, as its ↶ button does. Ctrl+Y or Ctrl+Shift+Z brings back the change undone last, if that was in this run. In a text field both keys stay the field's own.
- `tag:garden,workshop` finds files with one of the two tags; several `tag:` must still all match. With two or more tags in the search, the sidebar's tags offer a switch between *all* and *any of them*.
- The info pane estimates what a closed model weighs printed solid, for example "≈ 9.9 g PLA, solid". Pick the material under *Settings → Models & Units → Material for the weight*.
- Fixed: in plugin panels the 3D view no longer goes blank for a moment with every new preview; a click beside the number in a field followed by typing replaces the number instead of adding to it (5.0 and an 8 became 5.08); and a panel no longer keeps every preview it ever showed until it is closed.

**The viewer opens models much quicker** (new in 0.16)

- Meshgrove comes with a quick viewer: *Open with → Meshgrove Viewer* in your file manager shows a model alone in its window, without loading the library. With a GeForce RTX 3070 Ti, a 1 GB STL is now on the screen within a second, the program's start included (see the table).
- A large STL file is read by several threads that write its triangles straight to where the graphics card fetches them. Before, one thread moved them through memory some eight times. Every other format reaches the card the same way once it is read.
- The graphics come up from the program's first moment, beside the reading of the model instead of after the window.
- A large binary STL on a slow drive shows while it is still being read, and fills in. You can turn and zoom it meanwhile.
- On Windows the window no longer opens empty and fades in: it is there at once, with the model in it, or with the loading mark while a large one is on its way. A start also no longer spends 65 ms on translating a part of the interface's shader that no window uses.
- Until the model shows, from 0.15 to 0.16, the file in the system's cache:

| | small | 116 MiB | 500 MB | 1 GB |
|---|---|---|---|---|
| Linux, GeForce RTX 3070 Ti | 0.30 → 0.24 s | 0.38 → 0.27 s | 0.79 → 0.32 s | 1.40 → 0.37 s |
| Windows 11, GeForce RTX 3070 Ti | 0.65 → 0.41 s | 0.62 → 0.43 s | 0.70 → 0.53 s | 1.40 → 0.65 s |
| Windows 11 in a virtual machine, no graphics card | 0.52 → 0.16 s | 1.08 → 0.31 s | 3.24 → 0.62 s | 6.24 → 1.76 s |

- The first start after booting Windows is quicker too. The model window no longer waits for the search for slicers, mesh editors and printers that the settings do not name: their buttons follow a moment after the model. And from a hard disk, Meshgrove reads its program file as a whole instead of in hundreds of small pieces, which took a little over half the time in our tests. From an SSD there was not much to save.
- On Windows without a graphics card (virtual machines, remote sessions) Meshgrove now draws its windows about eight times as fast: 15 instead of 127 ms for a window of 1280 × 800. The gallery stays fluid while it makes thumbnails.
- The loading mark in the files area is three times as large, so you see that a folder is still being read.
- Fixed: closing a window while its model was still loading could crash Meshgrove on Linux with NVIDIA's driver.
- Fixed: on Windows without a graphics card, drawing the window and thumbnails at the same time could, rarely, crash Meshgrove.

**One-click updates on Linux too** (new in 0.15)

- With the .deb or .rpm, *Install* in the update window downloads and checks the new package and hands it to your system's package manager (PackageKit, which Discover, GNOME Software and Ubuntu's App Center use). The system asks for your password in its own window; Meshgrove never sees it. Then *Restart now*. Where PackageKit is missing, the window shows the command as before.
- Built from the source with `install.sh`, *Rebuild* fetches the new code in the folder it was built from and runs `packaging/install.sh` in the background, then offers the restart. It only goes ahead without changes of your own and when the branch just moves forward; otherwise it says why. You can keep working meanwhile, and *Cancel* stops the build until it installs.
- The update window that offers these buttons is the one of the version running: from 0.14 to 0.15 it still shows the command, from 0.15 on the button.

**Plugin panels that fit in** (new in 0.15) – the plugin parts of this release come from [Rec0iL](https://github.com/Rec0iL), thank you.

- The forms in a plugin's panel line up: one column of labels, fields that use the room there is, checkboxes one per line. The bar of buttons below a page stays in sight.
- A plugin can show its parts and patterns as pictures with their names under them, put its tools right over its 3D view, and light up the surface a click would pick.
- Sizes stand on the 3D view as in a drawing. Where the plugin allows it, click one and type the new size.
- [Bingrove 0.6](https://github.com/DonDavis-vibe/Bingrove/releases) and [Texgrove 1.2](https://github.com/DonDavis-vibe/Texgrove/releases) use all of it, with new panels in four steps. Texgrove 1.2 needs Meshgrove 0.15.

**Smaller things** (new in 0.15) – both from [Rec0iL](https://github.com/Rec0iL), thank you.

- *Settings → Appearance → Import theme file…* keeps a SolidCraft theme file of your own beside the others; right-click it to remove it.
- *Settings → Appearance → Background picture* puts a picture of your own behind the files, dimmed as far as you like.
- Fixed: typing a size on a plugin's 3D view could crash Meshgrove when the plugin gave the size's range the wrong way round.

**For plugin authors** (new in 0.15)

- Plugin API 0.4.0: `spacer` in rows, pictures with a `caption`, `mesh_picture` (a small picture of one of the plugin's meshes), text fields with `live`, and a `mesh_view` with `tools`, `caption`, `fit_model` and `dimensions` (sizes on the view, editable). A plugin that names API 0.4 is refused by older versions with "update Meshgrove". See [docs/plugins.md](https://github.com/DonDavis-vibe/MeshGrove/blob/main/docs/plugins.md) and the new [docs/plugin-design.md](https://github.com/DonDavis-vibe/MeshGrove/blob/main/docs/plugin-design.md) on how a panel should look and behave.
- The new fields on existing nodes stop Rust struct literals from compiling (E0063). Build those nodes with `Node::text_input`, `Node::image` and `Node::mesh_view` and set what you need afterwards.

**Meshgrove as a quick viewer** (new in 0.14)

- *Open with → Meshgrove Viewer* in your file manager shows a model in its model window alone: the 3D view with its standard views, measuring and the picture button, the model's facts and "open in" your slicer. The library is not loaded: no scan, no thumbnails, no index. Several files open in a window each, and *Show in Meshgrove* opens the main window at the file. The launcher comes with the .deb, the .rpm and `install.sh`.
- Beside it, *Open with → Meshgrove* always shows the main window; your file manager sets which of the two a double-click starts.
- On Windows and with the AppImage, where Meshgrove is one entry, *Settings → General → Opening models → From the file manager* makes it open models in the model window.
- In every model window, the left and right arrow keys show the previous and the next model of the folder, as a picture viewer does.
- *Wireframe* in the 3D view's bar (W in a model window) draws the edges of the triangles on the shaded surface; the picture export keeps them.
- The model window's facts now say what the info pane says: closed, the number of parts and the volume, or the open edges and other faults of the mesh. The check runs in the background once the model is shown, with or without a library.
- A model file dropped on a model window is shown in it; further ones dropped with it open in windows of their own. On Windows, macOS and X11; under Wayland the files do not arrive yet.
- The viewer starts quicker: the first model is read while the window and the graphics come up, and so are the system font and the programs' icons. The log (`meshgrove-viewer.log`) now says where a start spends its time and how long each model took to load.
- On Windows the start no longer waits for the 3D view's shaders, for a check of the graphics library that Meshgrove never uses, or for the search for printers and programs. Meshgrove now draws with DirectX wherever the graphics card speaks it; before it took Vulkan on NVIDIA cards, which comes up some 50 to 150 ms later. A model shows up to a quarter of a second sooner than in 0.13.
- Without a graphics card (virtual machines, remote sessions) a large model appears within a second or two instead of a quarter of a minute: a 116 MiB model took 15 s in a Windows VM and now takes 1.5 s. The 3D views draw in simple quality there, whatever is set, and *Settings → 3D view* says so; thumbnails and saved pictures keep their smoothed edges. With a graphics card nothing changes.
- The mesh check of a large model needs a third less memory at its peak and about a third less time. It finds the same.

**Updates from inside Meshgrove** (new in 0.13)

- Meshgrove asks once whether it may look for new versions; until you say yes, nothing is sent. Then it asks GitHub at start and once a day, one request with nothing about you, your files or this computer. *Settings → General → Updates* changes the answer, *Settings → About* has *Check now*, and `MESHGROVE_UPDATE_CHECK=0` turns it all off.
- A newer version shows as a pill in the title bar. Its window has the release notes, *Skip this version* and *Later*, and where Meshgrove can replace itself safely, one click: the AppImage and the Windows ZIP swap in place and restart, the Windows installer updates in the same folder and starts Meshgrove again, on macOS the disk image opens. For .deb and .rpm the window shows the command to copy.
- Every download must match its SHA-256 in the release's new `SHA256SUMS.txt` before anything changes. The program keeps its path, so launchers, menu entries, shortcuts and the AI apps' connections keep working; an AppImage keeps its file name too.
- 0.13 itself is installed by hand once; from then on the next version comes with one click.

**Import: pick the library, sort in at once** (new in 0.13)

- With more than one library, the import view has a list for the library the files go to, next to the count of new files. It is the same setting as in *Settings → Library*, so the view always says where an import lands.
- *✨ Import and sort in* imports the ticked files and has your AI suggest their tags right away, as *✨ Sort in* does in the inbox. Accepting them marks the files done in the inbox, and Meshgrove offers to move them into the folders of their tags. The button is greyed out while the AI may not see the library the files go to.

**A new look: SolidCraft's UI kit** (new in 0.12) – the new interface, the duplicates work and most fixes of this release come from [@Rec0iL](https://github.com/Rec0iL), thank you.

- 27 themes under *Settings → General*: SolidCraft's 25 and Meshgrove's own look as Meshgrove Dark and Meshgrove Light. With none chosen, Meshgrove follows the system from dark to light and back. A font list shows each family in itself.
- A settings window with its pages in a list, a search over all of them, *Restore defaults* for the page shown, and OK, Cancel and Apply: a change shows at once, Cancel takes it back. Folder fields have a button that opens the system's folder dialog.
- Meshgrove draws its own title bar in the theme's colours on Linux and Windows, for the main window and the model windows; a switch goes back to the desktop's.
- Menus, dialogs, the sidebar, the toolbar and every pane are the kit's: an icon on each menu row, folds that slide, panes that glide into place and show where a dragged one will land. The AI chat is built from the kit's assistant parts.
- The import takes folders: a folder in an import folder that holds models (or an archive with models) comes into the library as a whole, and one the library already has is listed as known.
- Tag fields show the matching tags under them with their colours (Up and Down pick, Enter takes). A reference in a chat message can be clicked. On Linux, slicers and editors show their own icons.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-themes.png" alt="The same window in four of the 27 themes: Meshgrove Dark, Meshgrove Light, Amber Phosphor and Gruvbox Light" width="100%">

**Duplicates: whole archives at once, and how far the cleanup is** (new in 0.12)

- *Archives with extracted copies* settles all of them with one click: keep every archive and trash the extracted copies, or keep the copies and trash every archive that is extracted completely. The groups such a row settles no longer crowd the list below; a line says how many there are and shows them on request.
- Two archives that hold the same models: if one holds nothing the other lacks, it can go as a whole. *Archives that hold the same models* lists such pairs with a button per side; a side that would lose models says how many and stays disabled.
- A cleanup shows its progress: a bar on top counts the files, and each group or archive turns green from the left as its files go. A file that cannot be trashed (in use, drive gone) no longer stops the ones after it.

**Fixed** (new in 0.12)

- Nothing below a hidden folder is indexed any more, wherever a scan starts, and on Windows that includes folders hidden by their attribute (`AppData` in a home folder). On a library that is a whole drive, trashing files got its `.Trash-1000` indexed, and the trashed models showed as duplicates of the real ones; an existing index drops such rows with the next start.
- Cleaned-up duplicates no longer come back. The library counted all its files again after every thumbnail a view showed, so changed folders waited minutes to be listed. Now it counts once its queue is empty, and a changed folder is listed 1.5 s after the last change, 10 s after the first at the latest. Accepting suggestions and undo are quicker for the same reason.
- AI apps that check MCP answers strictly (Claude Code, the Claude Agent SDK) refused the answers of `find_duplicates`, `list_inbox`, `list_lists`, `check_printability` and `list_proposals`; a list now comes as `{"items": [...]}`.
- Trashed files no longer stay in sight in a search, a list or with *Include subfolders*.
- The chat's "@" list no longer makes the conversation jump with every letter, a click on an entry takes it, and an agent's failed answer is marked as failed.
- Files a plugin puts into the import folder now wait in the inbox to be put away, like anything imported. They counted as seen before and showed only in the import folder; files it puts into a folder of the library, beside their source or into a folder you chose still count as seen.

**For plugin authors** (new in 0.12)

- Plugin API 0.3: a panel can let you choose where its files go, any folder of any library instead of the inbox, a new one too, with Meshgrove's own folder chooser (`pick_folder`, `FolderPicked`, `Bundle.target`). The plugin gets a token for the folder, never its path, and needs no library access; what lands there is one step in the history like any bundle. Plugins written for 0.1 and 0.2 keep working; one that declares `api: "0.3.0"` needs Meshgrove 0.12 or newer. See [how to write a plugin](https://github.com/DonDavis-vibe/MeshGrove/blob/v@VERSION@/docs/plugins.md).
- Plugin panels are drawn with the new kit; plugins need no new version for it.

**Your AI agent answers the chat** (new in 0.10) – the agents, the review, archives and duplicates of this release come from [@Rec0iL](https://github.com/Rec0iL), thank you.

- The chat can be answered by an **AI agent installed on your computer** instead of an endpoint: Claude Code, Codex, Google Antigravity, Gemini CLI, OpenCode, Grok, Copilot CLI, Qwen Code, goose, or any command that speaks the Agent Client Protocol. Meshgrove finds the installed ones by itself (*Settings → AI & MCP → Who answers the chat*, with their sign-in state). Nobody is picked for you: under the message field you choose who answers, *Connect* starts the agent (or the first message does), and the settings can let the chat connect by itself when it opens, to the assistant used last or to one agent in particular. Nothing from the library goes out before your first message.
- The agent reaches the library through `meshgrove-mcp`. Meshgrove lets it run Meshgrove's own tools, which read or suggest for the review, and asks you in the chat before anything else it wants to run: a shell command, a file, whatever the agent brought. What it suggests shows as cards like the endpoint's; a needed sign-in shows a button or the command to run.
- A **searchable model picker** under the message field, for agents and endpoints alike: the list comes from the agent or the endpoint, OpenRouter's models fold under their vendors, and a model that is not listed can be typed. Beside it sit the endpoint's reasoning effort or whatever session options the agent offers. Picks are remembered per agent.
- The one-click actions go to whoever answers the chat; with an agent the task becomes a conversation of its own, with the results as a card to ask about. With an endpoint they now ask for no reasoning, so a thinking local model no longer spends its whole context on an inbox batch and answers nothing.
- The assistant can **ask you back**: its questions appear in the chat with radio buttons, checkboxes or a field for your own words; from an MCP app (Claude Desktop, Cursor …) they get a window of their own in Meshgrove, naming who asks. It can also suggest putting files, archives or folders into the system's trash, which always waits for the review, and, with *Allow the AI to move files between libraries* on, moves into another library you opened to it.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-assistant.png" alt="Settings → AI & MCP → Who answers the chat: the agents Meshgrove looks for, with the command that installs each" width="60%">

**The review: change before you accept, and watch it apply** (new in 0.10)

- Everything in a batch can be changed before accepting: type a tag of your own into the *+ own tag* field, rewrite a note (and choose whether it replaces the old one or goes below it), give a move another name or place, rename a list, switch it between print list and collection, untick items and set the copies. What you accept is what you see.
- A batch being applied stays in the list with a green sweep that follows the library's progress and fades out once the batch is recorded; the next batch's buttons land exactly where the clicked ones were. A backlog of hundreds of suggestions is settled with the pointer at rest, and the list no longer flickers or loses your ticks when it reloads.
- Accepted tag suggestions now remove what they say: a suggestion that only takes a tag away, or a tag merge, used to do nothing. A tag renamed through the AI keeps the spelling it was given instead of folding back to the old one.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-review-edit.png" alt="The review: a rename and a move with their names in editable fields, one name being edited, and below them a tag batch being applied with the green sweep following the progress" width="80%">

**Archives: browse, unpack, pack, add** (new in 0.10)

- ZIP, 7z, RAR and TAR open level by level like folders, with folder tiles and mosaics inside, also outside the library (in a downloads folder, in the import view); *Include subfolders* works inside them.
- Right-click → *Unpack* puts an archive's contents into a new folder named after it, beside it. *Pack as ZIP* makes a new ZIP of the selected files and folders under the name you type, *Add to archive* lists the ZIPs of the same folder to add the selection to, and Ctrl+V while a ZIP is open adds the copied files there. Only ZIP archives are written; 7z, RAR and TAR are unpacked. Nothing is ever replaced (a member of the same name stops the whole addition), and each operation is one entry in the history, which takes it back as long as the archive is unchanged since.
- Your assistant gets the same three operations (`list_archive`, `propose_archive`), always reviewed; the review shows what goes where.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-archive-menu.png" alt="The context menu of a folder and a model, selected together, with Pack as ZIP open: a field for the archive's name and the button that packs" width="60%">

**Duplicates: packed or extracted, one decision per archive** (new in 0.10)

- A model pack that lies in the library both as the ZIP and extracted gave one locked group per model, because a member of an archive cannot be trashed by itself. Now *Settings → Library → Duplicates* says which copy ★ suggests, the extracted or the packed one, so *All suggestions are fine* → *Clean up selected* settles them all at once. Above the groups, *Archives with extracted copies* lists each such archive and settles it with one click: keep the archive and trash its extracted copies, or keep the copies and trash the archive, the latter only once every model in it is extracted (the button says how many would be lost otherwise).
- *Ignore* keeps a group as it is: no longer listed, counted in the sidebar or badged on its tiles. *Show ignored* lists such groups again, with *Watch again* to undo it.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-duplicates-archives.png" alt="The duplicates view: above the groups, two archives with their extracted copies, buttons for all of them at once and Keep the archive or Keep the copies for each" width="80%">

**Smaller things** (new in 0.10)

- The context menu of a tile is grouped: opening, tags and lists, files, AI, trash. The usual ways to open a file stay on top; the default program, mesh editors, other slicers and plugins sit under *Open with*.
- List view: the preview column can be dragged wider (the rows follow), and its previews do what tiles do: folders fade through their pictures, resting the pointer on a model spins it, dragging turns it, the wheel zooms it.
- A tag whose files have all left the library is no longer listed in the sidebar with 0 files, nor seen by the AI as in use; it comes back with the files.
- Chat cards wrap in a narrow pane instead of cutting off their buttons.
- The inbox: Ctrl- and Shift-click select several files, Ctrl+A all of them, and the tags, lists and marks in Info apply to the whole selection; a tile's menu is the gallery's, with *Done* on top.
- *Place by tag* takes the files out of the inbox once their moves are accepted: they no longer stay listed there, and the count in the sidebar drops with them. A file whose move was skipped stays in the inbox; undo puts the others back.
- Config: `ai.assistant`, `ai.auto_connect`, `ai.agents`, `ai.agent_models`, `ai.agent_options`, `ai.cross_library_moves`, `ai.endpoint.reasoning_effort`, `duplicates_keep`, `list_columns.widths.preview`; all documented in the READMEs.

**Texgrove, the second plugin** (new in 0.9)

<img src="https://raw.githubusercontent.com/DonDavis-vibe/Texgrove/main/assets/banner.png" alt="Texgrove" width="80%">

- [Texgrove](https://github.com/DonDavis-vibe/Texgrove) puts textures onto your models as real geometry, relief the printer prints: knurls, hexagons, weaves, wood, leather and your own pictures, laid on from all round, round a cylinder or as a stamp where you click, outside only or everywhere, with the bottom left smooth.
- Right-click one or several models and choose *Apply texture …*; the textured file lands beside the original, with every setting in its note. A 3MF project keeps its other objects, plates and settings.
- Your AI can do it as well ("knurl the handle, 0.6 mm deep"); the file waits in the review. Get `texgrove.wasm` from [Texgrove's releases](https://github.com/DonDavis-vibe/Texgrove/releases) and install it in *Settings → Plugins*.

**Plugins work on your models** (new in 0.9)

- A plugin can take models straight from the gallery: right-click one or a whole selection and pick its entry, or use the button it adds in the Info pane. It may read exactly these files, also when it is not allowed to read the library.
- What it makes can land beside the original, under its own name, instead of in a new folder; the original is never touched, and undo removes only the new files.
- For a slicer project with several objects, a plugin swaps just the objects it changed: plates, settings and the other objects stay as they were.
- A plugin's 3D preview can be painted on: a brush (Shift erases) or a click on a surface, to show the plugin where its work goes. Pictures in a plugin's panel can be clicked, for a gallery to choose from.
- An AI can start work that takes longer than a minute: it runs in the background with progress and a cancel button in the status bar, and what it made always waits in the review, even with *Accept without review* or the chat's automatic mode on.

**A plugin's preview shows the space it plans for** (new in 0.9)

- A plugin can hand its 3D preview the space the model is meant to fit. [Bingrove 0.5](https://github.com/DonDavis-vibe/Bingrove/releases/tag/v0.5.0) shows the drawer, the shelf or the wall as a blue box round the plate and the bins, and the sides they stick out of turn red: a grid planned larger than its shelf shows before anything is printed. *Frame* above the preview hides it.

<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-plugin-frame.png" alt="Bingrove's panel for a shelf: the grid is 16 mm wider and 12 mm deeper than the board, two warnings say so, and the 3D preview outlines the board in red round the plate" width="80%">

**Smaller things** (new in 0.9)

- Signs such as ✔, ✖ and the ✨ of the AI actions show on Windows too, where some of them were empty boxes: every sign Meshgrove uses now comes in a font it brings along.
- Rows in a plugin's panel wrap when the panel is narrow, instead of running off its edge, and a scroll bar no longer covers the last line.
- For plugin authors: plugin API 0.2 brings all of the above to plugins; plugins written for 0.1 keep working. See [how to write a plugin](https://github.com/DonDavis-vibe/MeshGrove/blob/v@VERSION@/docs/plugins.md).

**Checked on Windows** (new in 0.8.3) – a day in a Windows 11 VM, and what Linux never showed:

- Files Windows marks hidden (`desktop.ini`, `Thumbs.db`) no longer show up as tiles; the two names are left out on every system, NTFS drives on Linux included.
- A file handed to Meshgrove from another program with its path spelled differently (`c:\…`) is found in the library with its tags; the same goes for a path through a symlink on Linux.
- The print list as CSV opens in Excel with umlauts and × intact.
- A STEP preview and its thumbnail no longer trip over each other while the file is tessellated.
- The context menu says *Explorer* on Windows and *Finder* on macOS.
- A plugin's files before there is a library (Bingrove on a fresh install): Meshgrove asks where they should go, that folder becomes the library, and the files come in with their tags and lists.
- A fresh install explains itself: the Info pane says there is no library yet and offers *Add this folder*; a plugin's refused bundle says why in your language; the Info pane's scroll bar stays visible.

**Plugins** (new in 0.8)

- Meshgrove can now be extended with plugins: small programs (WebAssembly) that bring tools and panels of their own. They run sealed off – no network, only their own folder, limited time and memory – and see your library only if you allow it. Nothing changes until you install one.
- *Settings → Plugins* looks for plugins in your Downloads, the import folders and Meshgrove's plugins folder and offers *Install*, or *Update* for a newer version; *Browse …* picks one by hand, and a `.wasm` dropped on the window is installed at once. What each plugin may do is up to you, one switch each: *Tools for the AI*, *Put files into the library*, *Read the library* (no, what local AI sees, or everything) and *Accept without review*.
- A plugin's panel opens from the *Plugins* menu as a tab of its own, with forms, tables (drag a column wider to read a value whole), a 3D preview on your printer's bed, a grid editor or a drawing canvas. Preview and Info fold away while it is in front, so the panel gets the room.
- What a plugin makes comes into the library as one change: a new folder of models with their tags, notes and print lists, which the history takes back with one click. Made from its panel, it goes in at once, and the panel hears whether it worked; asked for by an AI, it waits in the review.
- Plugin tools join the AI chat and `meshgrove-mcp`, so your assistants can use them too. Stopping the chat stops a running tool, and pictures a tool returns show in the chat.
- For developers: [how to write a plugin](https://github.com/DonDavis-vibe/MeshGrove/blob/v@VERSION@/docs/plugins.md), the `meshgrove-plugin-api` crate (MIT or Apache-2.0, so a plugin can use any license) and the small `hello-box` example.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-plugin.png" alt="Bingrove's panel as a tab: the drawer's grid of bins, the 3D preview inside the drawer's outline and the list of parts" width="49%">
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-plugin-settings.png" alt="Settings → Plugins: Bingrove installed, with the switches for what it may do" width="49%">
</p>

**Bingrove, the first plugin** (new in 0.8)

- [Bingrove](https://github.com/DonDavis-vibe/Bingrove) makes Gridfinity inserts for your drawers: give it the drawer's size, arrange the bins in the grid editor (move, resize, merge, split, add holders), and it puts the STLs, the print beds and a print list into your library. Magnet holes are an option, and calibration pieces test the fit before the big print.
- Your AI can do it as well: "Gridfinity inserts for my 250 × 305 mm drawer" in the chat or in an AI app.
- Get `bingrove.wasm` from [Bingrove's releases](https://github.com/DonDavis-vibe/Bingrove/releases) and install it in *Settings → Plugins*.

**Smaller things** (new in 0.8)

- Preview and Info fold away with » at the right above the files, or *View → Preview and info*; « brings them back. *Settings → General → Panes* switches off their folding away for plugin panels.
- Fixed (Windows): a folder's tile now shows models from its subfolders too, the inbox counts known files in subfolders, and a folder that is gone no longer leaves its subfolders behind in the index.

**From Downloads into the library** (since 0.7)

- Name a downloads folder in *Settings → Library → Import* (one click for your Downloads). At start, or with *⬇ Import* in the sidebar, Meshgrove shows the new models, G-code and archives with models in there; tick what should come in and it moves them into the library's landing folder (`Import`), across drives too, numbered when a name is taken. Archives come in whole or unpacked, as you choose. Files still downloading and content the library has already are left out.
- Imported files land in the inbox like any new file; the history brings them back to where they were. Power users let the import run by itself at start.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-import.png" alt="The import view: new files in Downloads with a tick each, archives whole or unpacked, Import selected" width="60%">
</p>

**Placed by tag** (since 0.7)

- A file in the landing folder that gets a theme tag – from you, from the inbox's *✨ Sort in* or from your assistant – is placed into that tag's folder (`Garten/`), with missing folders made. *Settings → Tags → Placement by tag* holds the folder for each theme and for your own tags, in order of precedence: with several tags, the topmost wins (your own tags before the themes, a deeper folder before a flat one; drag a row by its handle or use ▲▼ to reorder). The review shows the other folders that fit, to choose instead.
- Placement is a suggestion like an assistant's and waits in the review; with *Accept suggestions automatically* on, moves out of the landing folder are applied by themselves – but only when exactly one folder fits; otherwise the file waits for your choice. Your own folders are never rearranged without you: *Place by tag* in the context menu asks, and every move can be undone.
- Assistants over MCP learn the rules too (`list_tags` names each tag's folder, `library_overview` the landing folder) and the *eingang-einordnen* task places what it tags.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-placement-review.png" alt="The review with a placement batch: cable clips go to Workshop, and a soap dispenser tagged Bathroom and Kitchen has a menu to choose its folder" width="49%">
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-placement.png" alt="Settings → Tags → Placement by tag: the folder for each tag in order of precedence, an own tag (Craft fair) first" width="49%">
</p>

**Duplicates cleaned up at once** (since 0.7)

- After looking through the duplicates, tick the groups whose ★ copy is the right one – or *All suggestions are fine* – and *Clean up selected* moves the extra copies of all of them to the trash with one confirmation. Rather keep another copy? Point at it and click ☆ *Keep*.

**Cut and paste** (since 0.7)

- Ctrl+V (or *Paste* in the context menu, on a folder tile or the empty part of the view) copies the files on the clipboard into the folder: what you copied in Meshgrove with Ctrl+C, in Dolphin, Explorer or Finder, or paths as text. Taken names get a number, nothing is replaced, the copies keep their tags and notes (they are the same model), and the history undoes it.
- Ctrl+X (or *Cut*) marks the selection – the tiles fade – and the next paste moves the files instead: within a library with tags, notes and previews along, from elsewhere like an import; journalled and undoable like every move. Dolphin and Nautilus honour the cut marker, and what they cut is moved when pasted in Meshgrove.

**Smaller things** (since 0.7)

- *Zuletzt gedruckt / Last printed* below the favourites in the sidebar: the models you last sent to the slicer, newest first. How many it keeps (10 unless you change it, or off) is a slider in *Settings → Programs*.
- Sorting moved into its own toolbar button next to the folder/library switch, and files Meshgrove cannot show (stray `.txt`, `.ini` and the like) now come after the ones it can, whatever the sort order; the same menu turns that off.

**Your AI apps connect themselves** (since 0.6)

- While AI is on, Meshgrove adds itself to the assistants it finds on your computer – Claude Desktop, Claude Code, LM Studio, Cursor, VS Code, Codex, Gemini CLI, Copilot CLI, Windsurf, Zed and OpenCode – and *Settings → AI & MCP* lists them with their state. No more copying entries; restart an app once and it can use Meshgrove.
- Only Meshgrove's own entry changes in their settings, each file is kept as `.bak` before the first change, your own entries are left alone, and switching it off takes the entries out again. `meshgrove-mcp setup` (and `remove`) does the same from a terminal.
- The idea and the code that finds and edits the apps' settings come from [SolidCraft](https://github.com/tangency-labs/solidcraft) – thank you.

**Settings, rearranged** (since 0.6)

- The pages are grouped (display, printing, extend), each says in a line what it holds, and its sections fold away with a click on their title.
- Labels and controls sit in aligned columns, choices among a few are buttons side by side, and *Restore defaults* puts a page back to how Meshgrove comes (your library folders, programs, printers and AI permissions stay).

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-settings.png" alt="The settings: pages in groups, a search over all of them, the theme picker on General, Restore defaults, and OK, Cancel and Apply" width="60%">
</p>

**Reviewing suggestions** (since 0.6)

- A tick for each file and one for the whole batch: leave out what does not fit, then *Accept selected*.
- New, for experienced users: *Accept suggestions automatically*. New suggestions of AI apps and one-click actions are applied without the review; moves still wait for you, and everything can be undone in the history.
- Fixed: back in the library after a tag or a search, its folders had no pictures and files were missing until F5.


**Tiles your way** (since 0.5.2)

- *Settings → Tiles* shows a sample tile with every badge on it. Drag the file type, filament colours, duplicates, tags, print bed check, favourite and print state into any corner of the picture, reorder them within a corner, or drop them into a tray to hide them; a right-click does the same.
- Tags as names or colour dots, filament colours as dots or a stripe along the picture's edge, the bed check with text or as a symbol only, and file names on two, one or no lines, with or without the extension. The tile size and the folder previews have moved there too.
- Nothing changes until you change it: the standard layout looks exactly as before.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-tiles.png" alt="Settings → Tiles: a sample tile with the badges moved around, a hidden one in the tray, and how tags, filaments and the check look" width="60%">
</p>


**Your own AI, if you want it** (since 0.5) – optional and off until you switch it on. Meshgrove brings no AI of its own.

- **MCP server** `meshgrove-mcp`: Claude Desktop, Claude Code, LM Studio, Cursor, VS Code and other MCP assistants can search the libraries you open to them and suggest tags, notes, lists, moves and renames. Ready-made tasks: sort the inbox, put together a print list, clean up tags, tidy up a folder.
- **AI chat** with an OpenAI-compatible endpoint of your own (Ollama, LM Studio, llama.cpp, OpenAI, OpenRouter …): `@` adds files, folders, tags, lists, printers or a search as references, answers link the files they name.
- **One-click actions** that work with small local models too: sort a delivery from the inbox, suggest tags for the selection or right in the tag field, a print list from a description ("gifts under 2 h for the A1 mini").
- **You decide:** suggestions wait in a review with old → new; in the chat's automatic mode an undo arrow sits on your message. Moves always wait for the review and never overwrite anything. Everything accepted can be undone in the history.
- **Per library:** no AI, local AI only (for customer files) or cloud AI too, with or without thumbnails; an access log shows what was looked at.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-chat.png" alt="The AI chat with model links and a print list waiting for review" width="49%">
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-review.png" alt="The review: renames, a move into a new folder and tag suggestions" width="49%">
</p>
<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-ai-settings.png" alt="What AI may see, per library" width="60%">
</p>


**For several printers and customer files**

- **Several printers** with their build volumes, found in your slicers; `passt:"A1 mini"` and "fits on / too big for" everywhere.
- **Printability check:** open edges, non-manifold edges, several parts, volume, suspicious sizes (inches?), too big for every printer; `is:problem`.
- **Inbox:** everything new since the last time, grouped by the folder or ZIP it came in, with copies of files you already have counted as known.

<p>
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-inbox.png" alt="The inbox with a customer folder and a ZIP" width="49%">
<img src="https://github.com/DonDavis-vibe/MeshGrove/raw/v@VERSION@/docs/images/screenshot-checks.png" alt="Fits on / too big for each printer, and the printability check" width="49%">
</p>


**Lists, print log and more** (never released as 0.4, so here they are)

- ★ Favourites, collections (hand-picked or a saved search) and print lists with copies, ticked off as you print, exported as a PDF checklist or CSV.
- A print log (printed / failed) with `is:printed`, `is:unprinted`, `is:failed`.
- G-code previews with slicer, printer, print time and filament; readmes in the preview; a sortable list view; *Rescan folder*.
- Thanks to [@Rec0iL](https://github.com/Rec0iL): several slicers and mesh editors, found automatically in every common install, your own tag themes, files in inches and imperial display units, and 3D mice (SpaceMouse and DIY).
- The sidebar folds: lists, tags (each tag group too) and devices fold away with a click on their title, and stay folded.
- Fixed: models in a folder inside a ZIP or another archive get their sizes, check and duplicate matches; until now the library never finished "Indexing" for them.
- Fixed: copy and paste in text fields and the copy buttons (such as the MCP entry in Settings → AI & MCP), which did nothing before.
- Windows: Meshgrove now also writes its log to `meshgrove.log` (*Settings → About Meshgrove* shows where), so problems can be reported without a console.
- Fixed (Windows): the Claude Code command for the MCP server works in the command prompt (cmd) as well as in PowerShell.
- Fixed: the hints about the trash and copied files no longer name Dolphin on Windows and macOS.

## Downloads

Every package includes STEP previews (OpenCascade). Nothing needs to be built.

| System | File | Notes |
|---|---|---|
| **Windows** 10/11 x64 | `Meshgrove-@VERSION@-windows-x64-setup.exe` | Installer. Installs for your user without admin rights (or for all users), with a Start menu entry and "Open with" for STL, 3MF, STEP, OBJ, PLY and glTF files. SmartScreen may warn because the program is not signed: choose *More info → Run anyway*. |
| | `Meshgrove-@VERSION@-windows-x64-portable.zip` | The same without installing: unpack anywhere and start `meshgrove.exe`. |
| **macOS** 11 or newer, Apple Silicon and Intel | `Meshgrove-@VERSION@-macos-universal.dmg` | Open it and drag Meshgrove onto *Applications*. The app is not notarized, so on the first start right-click it and choose *Open*, or run `xattr -dr com.apple.quarantine /Applications/Meshgrove.app`. |
| **Linux** x86_64, any distribution | `Meshgrove-@VERSION@-x86_64.AppImage` | Make it executable (`chmod +x`) and start it. Runs on distributions from 2022 on (glibc 2.35, e.g. Ubuntu 22.04, Debian 12). |
| **Ubuntu 24.04** | `meshgrove_@VERSION@-1_ubuntu24.04_amd64.deb` | `sudo apt install ./meshgrove_…deb`. Uses the system's libarchive and OpenCascade, and adds the menu entry and Dolphin/file-manager thumbnails. Also for Linux Mint 22 and other 24.04-based systems. |
| **Ubuntu 26.04** | `meshgrove_@VERSION@-1_ubuntu26.04_amd64.deb` | As above, for Ubuntu 26.04 and systems based on it. |
| **Debian 13** | `meshgrove_@VERSION@-1_debian13_amd64.deb` | As above, for Debian 13 (trixie). |
| **Fedora 44** | `meshgrove-@VERSION@-1.fc44.x86_64.rpm` | `sudo dnf install ./meshgrove-…rpm`. Uses the system's libarchive and OpenCascade, with menu entry and thumbnails. |

- **PDF previews** need poppler's `pdftoppm` on all systems (`dnf`/`apt install poppler-utils`, `brew install poppler`, or poppler for Windows). The .deb and .rpm recommend it.
- Other distributions: take the AppImage, or build from source (see the [README](https://github.com/DonDavis-vibe/MeshGrove#installation)).

## Known limitations

- Linux is the main platform. The Windows and macOS builds are built and tested automatically but have seen little real-world use yet, so please [report problems](https://github.com/DonDavis-vibe/MeshGrove/issues).
- On Windows, "Open in slicer" always opens a new slicer window.
- The G-code view shows the extruded lines: travel moves and colours by line type are not shown yet, and Prusa's binary G-code (`.bgcode`) is not read.
- There are no thumbnails in Windows Explorer or the macOS Finder; the AppImage brings none for Linux file managers either (the .deb and .rpm do).

## License

Meshgrove is free software under the GPL-3.0-or-later. Each package contains `LICENSE` and `THIRD-PARTY-LICENSES.md` with the licenses of all libraries and fonts built into the program. The Windows, macOS and AppImage packages contain OpenCascade (LGPL-2.1) in the STEP helper; its source code is attached here as `opencascade-…-source.tar.gz`.

If Meshgrove saves you time, you can leave a tip on [Ko-fi](https://ko-fi.com/don_davis). Thanks!

<details>
<summary><b>🇩🇪 Kurzfassung auf Deutsch</b></summary>

**Meshgrove @VERSION@**: eine schnelle, native Galerie für 3D-Druck-Dateien unter Linux, Windows und macOS, mit echten Vorschauen für STL, 3MF, STEP, OBJ, PLY, glTF, G-code, Modelle in ZIP/7z/RAR, PDFs und Readmes, dazu Favoriten, Drucklisten und einem Druckprotokoll.

**Neu in 0.17:** **G-Code in 3D, Schicht für Schicht.** Ausgewählter G-Code zeigt seine Bahnen im 3D-Viewer, im Seitenbereich, in der großen Vorschau und im Modellfenster, jede Linie in der Farbe ihres Filaments, so breit wie die Düse und so hoch wie die Schicht. Ein Regler am rechten Rand zeigt den Druck bis zu einer Schicht, diese hervorgehoben, mit Nummer und Höhe neben dem Knopf: ziehen, klicken oder das Mausrad darauf drehen, nach einem Klick ↑/↓ eine Schicht, Bild↑/Bild↓ zehn, Pos1 und Ende zur ersten und obersten. Auch große Dateien folgen dem Regler sofort; unter Linux mit einer GeForce RTX 3070 Ti war eine 24-MB-Datei aus OrcaSlicer (700.000 Linien) nach 0,16 s gelesen und bereit, eine 150-MB-Datei (sechs Millionen Linien) nach 1,0 s. Geslicte Projekte aus Bambu Studio und OrcaSlicer (`.gcode.3mf`) zählen jetzt als G-Code: Druckzeit, Filament und Kosten aller Platten zusammen, Slicer und Drucker und die Warnung, wenn für einen anderen Drucker geslicet wurde; die Kachel zeigt das Plattenbild des Slicers, im Viewer zeigt jede Platte ihre Bahnen. Ein Doppelklick auf G-Code öffnet sein Modellfenster wie bei Modellen, und G-Code-Kacheln zeichnen jede Linie in ihrer Filamentfarbe. **Das Druckbett im Viewer:** *Ansicht → Druckbett* (oder B) legt das Bett deines Druckers im echten Maßstab unter das Modell: den ersten Drucker aus *Einstellungen → Drucker*, auf den das Modell passt, mittig wie im Slicer, gedreht, wenn es nur gedreht passt, mit roten Kanten, wo es übersteht, und einem Gitter alle 10 mm, kräftiger alle 50 mm. Der Knopf unten links wechselt den Drucker, *Bauraum* zeigt dessen Raum als blassen Kasten. Die Tasten 0–6 zeigen die Standardansichten wie in den Slicern (0 schräg, 1 oben, 2 unten, 3 vorne, 4 hinten, 5 links, 6 rechts), und ein Achsen-Kompass oben rechts zeigt per Klick das Modell von jeder Seite. **Kleinigkeiten:** Strg+Z nimmt die neueste Änderung im Verlauf zurück, Strg+Y oder Strg+Umschalt+Z holt die zuletzt zurückgenommene wieder, wenn das in diesem Lauf war. `tag:garten,werkstatt` findet Dateien mit einem der beiden Tags; bei zwei oder mehr gesuchten Tags schalten die Tags der Seitenleiste zwischen *alle* und *einer davon* um. Der Info-Bereich schätzt, was ein geschlossenes Modell massiv gedruckt wiegt, etwa „≈ 9,9 g PLA, massiv“; das Material steht unter *Einstellungen → Modelle & Einheiten → Material fürs Gewicht*. Behoben: In Plugin-Panels wird die 3D-Ansicht bei jeder neuen Vorschau nicht mehr kurz leer, ein Klick neben die Zahl in einem Feld und Tippen ersetzt die Zahl, statt sie zu verlängern, und ein Panel behält nicht mehr jede Vorschau, die es je gezeigt hat.

**Neu in 0.16:** **Der Viewer öffnet Modelle viel schneller.** Meshgrove bringt einen schnellen Viewer mit: *Öffnen mit → Meshgrove Viewer* im Dateimanager zeigt ein Modell allein in seinem Fenster, ohne die Bibliothek zu laden. Eine 1 GB große STL ist jetzt in weniger als einer Sekunde zu sehen, Programmstart inklusive: mit einer GeForce RTX 3070 Ti unter Windows 11 nach 0,65 statt 1,40 s, unter Linux nach 0,37 statt 1,40 s (Datei im Zwischenspeicher des Systems, weitere Werte in der Tabelle oben). Große STL-Dateien liest Meshgrove dafür auf mehreren Prozessorkernen und schreibt die Dreiecke direkt dorthin, wo die Grafikkarte sie abholt; auch jedes andere Format nimmt nach dem Lesen diesen Weg. Die Grafik startet im ersten Moment, neben dem Lesen des Modells statt nach dem Fenster. Eine große binäre STL auf einer langsamen Platte ist schon zu sehen, während sie noch gelesen wird, und füllt sich auf; drehen und zoomen kannst du sie dabei schon. Unter Windows öffnet sich das Fenster nicht mehr leer, sondern gleich mit dem Modell darin, bei großen Modellen zuerst mit dem Ladezeichen. Auch der erste Start nach dem Hochfahren von Windows geht schneller, vor allem von einer Festplatte. Unter Windows ohne Grafikkarte (virtuelle Maschinen, Remote-Sitzungen) zeichnet Meshgrove seine Fenster etwa achtmal so schnell, und die Galerie bleibt flüssig, während Vorschaubilder entstehen. Das Ladezeichen im Dateibereich ist dreimal so groß, so siehst du, dass ein Ordner noch gelesen wird. Behoben: Ein Fenster zu schließen, während sein Modell noch lud, konnte Meshgrove unter Linux mit NVIDIAs Treiber abstürzen lassen. Unter Windows ohne Grafikkarte konnte es in seltenen Fällen abstürzen, wenn es Fenster und Vorschaubilder gleichzeitig zeichnete.

**Neu in 0.15:** **Updates mit einem Klick auch unter Linux.** Mit dem .deb oder .rpm lädt *Installieren* im Update-Fenster das neue Paket, prüft es und übergibt es der Paketverwaltung deines Systems (PackageKit, über das auch Discover, GNOME Software und Ubuntus App Center installieren); das System fragt in seinem eigenen Fenster nach deinem Passwort, Meshgrove sieht es nie, danach *Jetzt neu starten*. Wo PackageKit fehlt, zeigt das Fenster wie bisher den Befehl. Mit `install.sh` aus dem Quellcode gebaut, holt *Neu bauen* im Ordner, aus dem gebaut wurde, den neuen Stand und führt `packaging/install.sh` im Hintergrund aus, dann bietet es den Neustart an; es legt nur los ohne eigene Änderungen und wenn der Zweig nur vorspult, sonst sagt es, warum. Du kannst solange weiterarbeiten, und *Abbrechen* hält den Bau an, bis er installiert. Die Knöpfe hat das Update-Fenster der laufenden Version: von 0.14 auf 0.15 zeigt es noch den Befehl, ab 0.15 den Knopf. **Plugin-Panels, die zu Meshgrove passen** (von Rec0iL, danke): Die Formulare eines Plugin-Panels stehen bündig, mit einer Spalte für die Beschriftungen und einem Kästchen pro Zeile, und die Knopfleiste unter einer Seite bleibt sichtbar. Plugins zeigen ihre Teile und Muster als Bilder mit Namen darunter, legen ihre Werkzeuge direkt über die 3D-Ansicht und lassen die Fläche aufleuchten, die ein Klick wählen würde. Maße stehen wie in einer Zeichnung an der 3D-Ansicht; wo das Plugin es erlaubt, klickst du eins an und tippst das neue Maß. [Bingrove 0.6](https://github.com/DonDavis-vibe/Bingrove/releases) und [Texgrove 1.2](https://github.com/DonDavis-vibe/Texgrove/releases) nutzen das alles, mit neuen Panels in vier Schritten; Texgrove 1.2 braucht Meshgrove 0.15. **Kleinigkeiten** (auch von Rec0iL, danke): *Einstellungen → Erscheinungsbild → Theme-Datei importieren…* legt eine eigene SolidCraft-Theme-Datei zu den anderen, ein Rechtsklick entfernt sie wieder; unter *Hintergrundbild* liegt ein eigenes Bild hinter den Dateien, so weit abgedunkelt, wie du willst. Behoben: Ein Maß an der 3D-Ansicht eines Plugins zu tippen, konnte Meshgrove abstürzen lassen, wenn das Plugin den Bereich verkehrt herum angab. **Für Plugin-Autoren:** Plugin-API 0.4.0 mit `spacer`, Bildern mit `caption`, `mesh_picture`, `live`-Textfeldern und `tools`, `caption`, `fit_model` und `dimensions` am `mesh_view`; die neuen Felder an bestehenden Knoten lassen Rust-Struct-Literale nicht mehr bauen (E0063), also `Node::text_input`, `Node::image` und `Node::mesh_view` nehmen.

**Neu in 0.14:** Meshgrove als **schneller Betrachter**: *Öffnen mit → Meshgrove Viewer* im Dateimanager zeigt ein Modell allein im Modellfenster – die 3D-Ansicht mit Standardansichten, Messen und Bild-Knopf, die Daten des Modells und „Öffnen in“ deinem Slicer. Die Bibliothek wird dabei nicht geladen: kein Einlesen, keine Vorschaubilder, kein Index. Mehrere Dateien öffnen je ein Fenster, *In Meshgrove zeigen* öffnet das Hauptfenster bei der Datei. Der Starter kommt mit .deb, .rpm und `install.sh`; *Öffnen mit → Meshgrove* zeigt immer das Hauptfenster, und dein Dateimanager legt fest, was ein Doppelklick startet. Unter Windows und mit dem AppImage, wo Meshgrove nur einen Eintrag hat, öffnet es Modelle mit *Einstellungen → Allgemein → Modelle öffnen → Aus dem Dateimanager* im Modellfenster. In jedem Modellfenster blättern die Pfeiltasten links und rechts durch den Ordner, wie in einem Bildbetrachter. *Drahtgitter* in der Leiste der 3D-Ansicht (im Modellfenster Taste W) zeigt die Kanten der Dreiecke, auch im gespeicherten Bild. Das Modellfenster sagt jetzt, was der Info-Bereich sagt: geschlossen, Zahl der Teile und Volumen, oder offene Kanten und andere Fehler des Netzes; die Prüfung läuft im Hintergrund, sobald das Modell zu sehen ist, mit oder ohne Bibliothek. Eine auf ein Modellfenster gezogene Modelldatei wird darin gezeigt, weitere öffnen eigene Fenster (unter Windows, macOS und X11; unter Wayland kommen die Dateien noch nicht an). Der Betrachter startet schneller: Er liest das erste Modell, während Fenster und Grafik hochfahren. Unter Windows wartet der Start nicht mehr auf die Shader der 3D-Ansicht und die Suche nach Druckern und Programmen, und Meshgrove zeichnet mit DirectX, wo die Grafikkarte es kann; ein Modell erscheint bis zu eine Viertelsekunde früher als in 0.13. Ohne Grafikkarte (virtuelle Maschinen, Remote-Sitzungen) erscheint ein großes Modell nach ein, zwei Sekunden statt nach einer Viertelminute; die 3D-Ansichten zeichnen dort in einfacher Qualität, Vorschaubilder und gespeicherte Bilder behalten ihre geglätteten Kanten. Die Netzprüfung eines großen Modells braucht in der Spitze ein Drittel weniger Speicher und etwa ein Drittel weniger Zeit.

**Neu in 0.13:** **Updates aus Meshgrove heraus**: Meshgrove fragt einmal, ob es nach neuen Versionen suchen darf; bis du Ja sagst, geht nichts hinaus. Danach fragt es GitHub beim Start und einmal am Tag, mit einer einzigen Anfrage ohne Angaben über dich, deine Dateien oder deinen Rechner. *Einstellungen → Allgemein → Updates* ändert die Antwort, *Einstellungen → Über Meshgrove* hat *Jetzt prüfen*, und `MESHGROVE_UPDATE_CHECK=0` schaltet alles ab. Eine neue Version erscheint in der Titelleiste; ihr Fenster zeigt die Release-Notes, *Diese Version überspringen* und *Später* und, wo Meshgrove sich sicher selbst ersetzen kann, den Knopf für ein Update mit einem Klick: AppImage und Windows-ZIP tauschen sich an Ort und Stelle aus und starten neu, der Windows-Installer aktualisiert im selben Ordner und startet Meshgrove wieder, unter macOS öffnet sich das Disk-Image, für .deb und .rpm zeigt das Fenster den Befehl zum Kopieren. Jeder Download muss vorher zu seiner SHA-256-Summe in der neuen `SHA256SUMS.txt` passen. Das Programm behält seinen Pfad, also funktionieren Starter, Menüeinträge, Verknüpfungen und die Verbindungen der KI-Apps weiter. 0.13 selbst wird einmal von Hand installiert, ab dann kommt die nächste Version mit einem Klick. Beim **Import** wählt eine Liste neben der Zahl der neuen Dateien die Bibliothek, in die sie kommen (dieselbe Einstellung wie unter *Einstellungen → Bibliothek*), und *✨ Importieren und einordnen* lässt deine KI gleich Tags vorschlagen, wie *✨ Einordnen* im Eingang. Mit dem Annehmen sind die Dateien im Eingang erledigt, und Meshgrove bietet an, sie in die Ordner ihrer Tags zu verschieben.

**Neu in 0.12** (neue Oberfläche, Duplikate und Korrekturen von [@Rec0iL](https://github.com/Rec0iL), danke!)**:** Ein **neues Aussehen** mit dem UI-Kit von SolidCraft: 27 Themes unter *Einstellungen → Allgemein*, darunter Meshgroves eigenes als Meshgrove Dark und Light, ein Einstellungsfenster mit Suche und OK, Abbrechen und Übernehmen, eine eigene Titelleiste unter Linux und Windows, neue Menüs, Dialoge und Bereiche, und der Import nimmt ganze Ordner. Bei den **Duplikaten** erledigt ein Klick alle Archive mit entpackten Kopien auf einmal (Archive behalten oder vollständig entpackte Archive wegwerfen), und die Gruppen, die sie erledigen, verschwinden aus der Liste darunter. Von zwei Archiven mit denselben Modellen kann das enthaltene als Ganzes weg. Das Aufräumen zeigt seinen Fortschritt, oben als Balken und auf jeder Karte grün von links; eine Datei, die nicht in den Papierkorb kann, hält die übrigen nicht mehr auf. Behoben: Unter versteckten Ordnern wird nichts mehr eingelesen, unter Windows auch nicht unter per Attribut versteckten wie `AppData` (der Papierkorb `.Trash-1000` einer ganzen Platte tauchte sonst als Duplikate auf), aufgeräumte Duplikate kommen nicht mehr zurück, Dateien im Papierkorb verschwinden auch aus Suche und Listen, weil die Bibliothek nicht mehr nach jedem Vorschaubild alle Dateien neu zählt, und KI-Apps, die MCP-Antworten streng prüfen (Claude Code), nehmen jetzt auch Listen an, und was ein Plugin in den Import-Ordner legt, wartet jetzt wie jeder Import im Eingang aufs Einsortieren. Für Plugin-Autoren: Plugin-API 0.3. Ein Plugin-Panel kann dich mit Meshgroves eigener Ordnerauswahl wählen lassen, in welchen Ordner welcher Bibliothek seine Dateien kommen, auch in einen neuen; das Plugin sieht dabei keine Pfade. Plugins für 0.1 und 0.2 laufen weiter.

**Neu in 0.10** (Agenten, Prüfliste, Archive und Duplikate von [@Rec0iL](https://github.com/Rec0iL), danke!)**:** Den KI-Chat beantwortet jetzt wahlweise ein **KI-Agent auf deinem Rechner** – Claude Code, Codex, Antigravity, Gemini CLI, OpenCode, Grok, Copilot CLI, Qwen Code, goose oder jedes andere Programm, das das Agent Client Protocol spricht. Meshgrove findet die installierten selbst (*Einstellungen → KI & MCP → Wer den Chat beantwortet*), du wählst unter dem Eingabefeld, wer antwortet, und *Verbinden* startet ihn; auf Wunsch verbindet sich der Chat beim Öffnen von selbst. Der Agent erreicht die Bibliothek über `meshgrove-mcp`, Meshgroves eigene Werkzeuge darf er nutzen, vor allem anderen fragt er dich im Chat. Dazu eine durchsuchbare Modellauswahl mit Reasoning-Stufe für Agenten und Endpunkte, Rückfragen des Assistenten als Fragen im Chat (aus KI-Apps in einem eigenen Fenster), Löschvorschläge in den Papierkorb (immer über die Prüfliste) und auf Wunsch Verschiebungen in eine andere Bibliothek. In der **Prüfliste** lässt sich vor dem Annehmen alles ändern – eigene Tags, Notizen, Ziel und Name einer Verschiebung, Listenname, -art und -einträge –, ein laufender Block zeigt seinen Fortschritt als grünen Balken, und die Knöpfe des nächsten Blocks landen genau unter dem Zeiger; Tag-Vorschläge entfernen jetzt auch, was sie entfernen sollen. **Archive** (ZIP, 7z, RAR, TAR) öffnen sich Ebene für Ebene wie Ordner, auch außerhalb der Bibliothek; per Rechtsklick *Entpacken*, *Als ZIP packen* und *Zum Archiv hinzufügen* (Strg+V in ein offenes ZIP geht auch) – nur ZIP wird geschrieben, nichts wird je ersetzt, der Verlauf nimmt alles zurück; die KI kann dasselbe vorschlagen. Bei den **Duplikaten** entscheidet eine Einstellung, ob bei gepackt *und* entpackt vorliegenden Modellen ★ die entpackte oder die gepackte Kopie vorschlägt, und über den Gruppen wird jedes Archiv mit einem Klick erledigt: Archiv behalten oder Kopien behalten. *Ignorieren* nimmt eine Gruppe aus der Liste. Kleineres: im Eingang lassen sich mehrere Dateien markieren (Strg/Umschalt-Klick, Strg+A) und zusammen taggen, mit *Nach Tag ablegen* verschobene Dateien verlassen den Eingang (auch in der Zahl der Seitenleiste), das Kachelmenü ist in Gruppen geordnet (seltene Öffnen-Wege unter *Öffnen mit*), die Vorschau-Spalte der Listenansicht lässt sich breiter ziehen und ihre Bilder verhalten sich wie Kacheln, Tags ohne Dateien verschwinden aus der Seitenleiste, Chat-Karten brechen in schmalen Bereichen um.

**Neu in 0.9:** Plugins arbeiten an deinen Modellen. Per Rechtsklick auf ein oder mehrere Modelle (oder über ihren Knopf im Info-Bereich) bekommt ein Plugin genau diese Dateien; was es macht, landet auf Wunsch neben dem Original, und in einem 3MF-Projekt tauscht es nur die geänderten Objekte aus – Platten, Einstellungen und die anderen Objekte bleiben. In der 3D-Vorschau eines Plugins lässt sich malen, und Arbeit, die deine KI anstößt, läuft im Hintergrund und wartet danach immer in der Prüfliste. Zweites Plugin ist [Texgrove](https://github.com/DonDavis-vibe/Texgrove): Texturen als echte Geometrie – Rändel, Waben, Holz, Leder oder eigene Bilder –, als neue Datei neben dem Original. Bingroves Vorschau zeigt den Platz, für den es plant (Schublade, Regal, Wand), und *Rahmen* blendet ihn aus. Behoben: Zeichen wie ✔ und ✨ erscheinen auch unter Windows, und Zeilen in Plugin-Panels brechen um. Für Plugin-Autoren: Plugin-API 0.2, für 0.1 geschriebene Plugins laufen weiter.

**Seit 0.8:** Plugins – kleine Programme (WebAssembly), die Meshgrove um eigene Werkzeuge und Panels erweitern. Sie laufen abgeschottet (kein Netz, nur ihr eigener Ordner) und sehen deine Bibliothek nur, wenn du es erlaubst. *Einstellungen → Plugins* findet sie in Downloads, den Import-Ordnern und im Plugin-Ordner und bietet *Installieren* oder *Aktualisieren* an; *Durchsuchen …* oder eine aufs Fenster gezogene `.wasm` gehen auch. Was jedes Plugin darf – *Werkzeuge für die KI*, *Dateien in die Bibliothek legen*, *Bibliothek lesen*, *Ohne Prüfung übernehmen* –, schaltest du einzeln frei. Ein Plugin-Panel öffnet sich über das Menü *Plugins* als eigener Tab, mit Formularen, Tabellen (Spalten lassen sich breiter ziehen), 3D-Vorschau auf dem Druckbett und Raster-Editor; Vorschau und Info klappen dabei weg. Was ein Plugin erzeugt, kommt als eine Änderung in die Bibliothek – ein neuer Ordner mit Tags, Notizen und Drucklisten – und lässt sich im Verlauf mit einem Klick zurücknehmen. Die Werkzeuge der Plugins stehen auch im KI-Chat und über `meshgrove-mcp` deinen KI-Apps zur Verfügung. Erstes Plugin ist [Bingrove](https://github.com/DonDavis-vibe/Bingrove): Gridfinity-Einsätze für deine Schubladen, im Raster-Editor angeordnet, mit Haltern, Magnetlöchern und Kalibrierteilen, als STLs, Druckbetten und Druckliste direkt in der Bibliothek – auch auf Zuruf deiner KI (die `bingrove.wasm` gibt es bei den Bingrove-Releases). Vorschau und Info lassen sich außerdem von Hand mit » einklappen. Behoben (Windows): Ordner-Kacheln zeigen auch Modelle aus Unterordnern, und der Eingang zählt bekannte Dateien in Unterordnern mit.

**Seit 0.7:** Nenne unter *Einstellungen → Bibliothek → Import* deinen Download-Ordner, und Meshgrove zeigt beim Start oder über *⬇ Import* in der Seitenleiste, welche neuen Modelle, G-Codes und Archive dort liegen; ein Klick holt sie in den Landeordner der Bibliothek (verschoben, auch über Laufwerke hinweg, Archive ganz oder entpackt, rückgängig machbar). Bekommt eine Datei dort einen Themen-Tag, legt Meshgrove sie in den Ordner des Tags ab – nach den Regeln unter *Einstellungen → Tags → Ablage nach Tag* (bei mehreren Tags zählt der oberste; die Prüfliste bietet die anderen passenden Ordner an), als Vorschlag in der Prüfliste oder mit „automatisch annehmen“ von selbst, wenn genau ein Ordner passt. Deine eigenen Ordner werden nie ungefragt umgeräumt; „Nach Tag ablegen“ im Rechtsklick-Menü fragt immer. Strg+V (oder „Einfügen“ im Rechtsklick-Menü) kopiert Dateien aus der Zwischenablage in den Ordner – aus Meshgrove, dem Dateimanager oder als Pfade – ohne etwas zu ersetzen, mit Tags und Notizen und rückgängig machbar; nach Strg+X („Ausschneiden“) verschiebt das Einfügen stattdessen. Bei den Duplikaten hakst du nach der Sichtung die Gruppen ab, deren ★-Kopie passt, und bereinigst alle auf einmal; ☆ *Behalten* wählt eine andere Kopie. Dazu „Zuletzt gedruckt“ in der Seitenleiste (die zuletzt an den Slicer geschickten Modelle) und ein eigener Sortier-Knopf, bei dem unterstützte Dateien zuerst kommen. Dein KI-Assistent kennt die Regeln ebenfalls.

**Seit 0.6:** Meshgrove trägt sich selbst bei deinen KI-Apps ein (Claude Desktop, Claude Code, LM Studio, Cursor, VS Code, Codex, Gemini CLI und weitere; Idee und Code von SolidCraft) – kein Eintrag muss mehr kopiert werden. Die Einstellungen sind neu geordnet: Seiten in Gruppen, einklappbare Abschnitte, ausgerichtete Zeilen und „Standard wiederherstellen“. In der Prüfliste gibt es Häkchen pro Datei und pro Block, und wer möchte, lässt neue Vorschläge automatisch annehmen (Verschiebungen warten immer). Behoben: Nach einem Tag oder einer Suche zeigte die Bibliothek ihre Ordner ohne Bilder, bis man F5 drückte.

**Seit 0.5:** mehrere Drucker, ein Druckbarkeits-Check und ein Eingang für neue Dateien und Kundenlieferungen. Dazu, freiwillig und ab Werk aus, deine eigene KI: ein MCP-Server für Claude, LM Studio, Cursor & Co. und mit eigenem Endpunkt (Ollama, LM Studio, OpenAI-kompatibel) ein KI-Chat mit `@`-Verweisen und Ein-Klick-Aktionen. Die KI schlägt vor, du nimmst an, und alles lässt sich rückgängig machen. Außerdem lassen sich Listen, Tags und Tag-Gruppen in der Seitenleiste einklappen, und Kopieren und Einfügen in Textfeldern funktioniert.

**Seit 0.5.2:** Unter *Einstellungen → Kacheln* stellst du an einer Beispielkachel selbst zusammen, welche Markierungen wo auf den Kacheln stehen: einfach in eine Ecke ziehen oder ausblenden, dazu Tags als Namen oder Punkte, Filamente als Punkte oder Streifen und den Dateinamen ein- oder zweizeilig, mit oder ohne Endung. Unter Windows schreibt Meshgrove jetzt eine Log-Datei (`meshgrove.log`, Pfad unter *Über Meshgrove*), der MCP-Befehl für Claude Code funktioniert auch in der Eingabeaufforderung, und die Hinweise zu Papierkorb und kopierten Dateien nennen nicht mehr Dolphin.

**Installation** (alle Pakete können STEP, nichts muss gebaut werden):
- **Windows:** `…-windows-x64-setup.exe` ausführen. Installiert ohne Adminrechte für dich (oder für alle Benutzer), mit Startmenü-Eintrag und „Öffnen mit“ für STL, 3MF, STEP, OBJ, PLY und glTF. Bei der SmartScreen-Warnung *Weitere Informationen → Trotzdem ausführen* wählen. Ohne Installation: die `…-portable.zip` entpacken und `meshgrove.exe` starten.
- **macOS** (Apple Silicon und Intel): die DMG öffnen, Meshgrove auf *Programme* ziehen und beim ersten Start mit Rechtsklick → *Öffnen* starten.
- **Linux:** das AppImage ausführbar machen und starten (jede Distribution ab 2022). Für Ubuntu 24.04/26.04 und Debian 13 gibt es .deb-Pakete, für Fedora 44 ein .rpm; diese nutzen libarchive und OpenCascade des Systems und bringen Menüeintrag und Vorschaubilder für Dolphin mit.
- **PDF-Vorschauen** brauchen auf allen Systemen poppler.

Probleme bitte im [Issue-Tracker](https://github.com/DonDavis-vibe/MeshGrove/issues) melden. Wenn dir Meshgrove Zeit spart, freuen wir uns über ein Trinkgeld auf [Ko-fi](https://ko-fi.com/don_davis).

</details>
