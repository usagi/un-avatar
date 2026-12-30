# U.N. Avatar User Manual

[日本語](manual.ja.md) · [README](../README.md)

## Quick start in 3 steps

1. **Open**: Extract the whole Windows ZIP and open `un-avatar.exe` (or open it from UNPM).
2. **Choose an avatar**: Press **Choose an avatar**, or drop a file onto the window. It goes on stage right away. For a VRChat avatar, drop the `.unitypackage` or ZIP you bought to open the [dressing screen](vrc-avatar.en.md). VRM files work as they are.
3. **Receive it in OBS**: Add a "Spout2 Capture" source in OBS and pick the same name as **Name shown in OBS**.

**Before updating** — Close the app and back up your settings. To go back, restore the previous version and its matching settings.

**Background and frame** — Select the avatar on stage and open **Settings → Output and window**. Enable **Clear background** for transparency in OBS. Set **Show the window frame** separately. Select **Save**, then **Call again now** if prompted. This briefly interrupts video, so check it before going live.

New avatars are set to receive motion from U.N. Motion.

**Upgrading from an older version** — Update both sender and receiver to versions that support UNLink. Keeping your settings does not make a Zenoh-only app compatible. Match the motion name in Motion and Avatar on this PC. For another PC, find the sender and pair again with its code instead of reusing a TCP address.

## Screens

### Stage

Every running avatar stands here. Select one to change its **outfit, accessories, length and size, expression, and framing** on the spot. Outfits are chosen by picture. If you pick another one during a change, the last one you picked comes next. When motion is missing, the heading and the gold button show the next step.

**Motion**, near the bottom of the right column, shows which app moves the body, face, eyes, hands and mouth. If your avatar is stuck in an odd pose, press **Reset pose**. The bones and expressions return to how they started, and your avatar follows again as soon as motion arrives.

![Stage](images/manual-home-en.png)

### Avatars

The six tabs below the avatar name stay in view as you scroll. The underline marks the current tab. Each avatar and tab keeps its own scroll position until you close the window. Use Tab and Shift+Tab to move between controls and Page Up or Page Down to scroll a list or panel.

The stage panel keeps the selected avatar’s name and status visible. Check reception in OBS separately from Spout2 output. If output fails, open **Settings → Log** and select a row to read the whole message.

Choose on the left, change on the right. Adjust the **Look** while watching the live picture. A bar at the bottom appears while changes are unsaved.

![Avatar look](images/manual-avatars-en.png)

### Dress an avatar

Pick an avatar and outfits straight from the `.unitypackage` files you bought, and call the avatar on stage. You do not need Unity. See [Put your VRChat avatar on stage](vrc-avatar.en.md).

![Dressing screen](images/manual-dress.png)

### Check a sleeve that clips

Select the avatar on stage and choose **Adjust outfit fit**. Click the problem area on the .unavatar model. Hover over **Body** and **Outfit** candidates to preview the affected area. The simplified view is for editing. The available shapes depend on the model.

**Save & apply** changes only this outfit on this avatar. Use **View stage → Inspect in detail** to check another angle without moving the camera on your stream.


## FAQ

### Q1. My avatar does not show up in OBS
Check that **Avatars → Output and window → Send to OBS** is on, and that the name chosen in OBS matches **Name shown in OBS**.

### Q2. The avatar just stands there and does not follow me
No motion is arriving. Select the avatar on the stage and press **Open U.N. Motion**. For another tracking app, turn on **Avatars → Motion → Other apps (VMC)**.
Update U.N. Avatar 3.0 and U.N. Motion 2.0 together. If only one of them is older, they do not connect even on the same PC.

### Q3. How do I show several avatars at once?
Add more with **Add an avatar** or **Duplicate**, then call them from **Backstage** below the stage.

<details>
<summary>Details (outfits, controls, receiving, files, updates)</summary>

### Requirements
- Windows 10 or 11 (64-bit), and a GPU with DirectX 12 or Vulkan
- If it does not open and reports a missing VCRUNTIME140.dll, install the [Visual C++ Redistributable (x64)](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) from Microsoft.

### Outfits

- If toes stick through shoes, rebuild the outfit from the original packages. Avatar looks for a foot pose that fits the shoes.
- If fabric looks metallic, try **Match outfit materials to the FBX** when creating the file. This applies to all outfits in that file. If it changes an intentional material override, turn it off and rebuild.
- Under **Avatars → Basics → Outfit changes**, choose Dissolve (default), Wipe, Crossfade, Slide or No entrance or exit. Your choice takes effect on the next change. Press **Save** to keep it for the next session.
- **Choose an image or video** replaces the hanger. Keep the file in place. If it cannot be read, the default sign appears. **Use the default** leaves your file intact.
- PNG, APNG, GIF and WebP support up to 4096 pixels per side and 16 MiB. MP4 and WebM support up to 64 MiB and play at 24 fps.
- **First video** · On Windows x64, if FFmpeg is missing, choose OK to download about 179 MB from [FFmpeg-Builds](https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/tag/autobuild-2026-11-30-12-45). UNA checks the download and loads your video locally. No upload, administrator access or restart is required. Cancel keeps the current sign.
- **Manual setup** · If unavailable, add a trusted FFmpeg to PATH and restart UNA and Renderer. The dedicated copy is in %LOCALAPPDATA%\UN Avatar\tools\ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1. If damaged, close both apps, move only this folder aside and select the video again.
- Use up to 10 seconds for videos and animations, with at most 300 frames for animated images. **Wait for one full play before returning** waits for both the first cycle and the outfit. Only the visuals repeat if changing takes longer.
- Videos with audio start at 100% volume. Set **Video volume** to 0% to mute. In OBS, capture Renderer application audio separately from the Spout image.
- The outfits chosen in **Avatars → Dress an avatar** are listed here. For an avatar you changed in Unity, register outfits in **Wardrobe** in the U.N. Avatar Exporter and export it.
- To add or remove outfits later, press **Avatars → Basics → Change outfits**. You can also [mix pieces of different outfits](vrc-avatar.en.md#take-the-top-and-the-shoes-from-different-outfits) there.
- Pictures start empty, or as the samples made during export. Once worn, an outfit shows how it looked on stage.
- For a VRM avatar, export the same character once per outfit and add the files: **Avatars → Basics → Add outfit files**, then save and call the avatar again. The outfits appear on the stage. In VRoid Studio, change the clothes and export under another name. The avatar keeps moving in the current outfit for the few seconds it takes to load the next one. Mixing pieces and taking accessories on and off is not possible with VRM.
- **What this file keeps**, at the bottom of **Avatars → Basics**, shows for each part, such as materials, swaying parts, and particles, what appears as in the original, what is only close, and what is missing. When you report a problem, press **Copy for a report** and paste the text. It does not contain the name of the avatar or the location of the file. With several outfit files, only the first model is covered.
- The terms of use set by the author of a VRM, such as who may use it, commercial use, and credit, are at the bottom of **Avatars → Basics**. With several outfit files, only the terms of the first model are shown.

### Accessories (VRChat avatars)
- Select someone on the stage to see what the current outfit lets you put on or take off. A check mark means it is worn.
- The list holds the switches from the VRChat menu (Expressions Menu and Modular Avatar, including color and material changes) and separate parts such as hats, glasses, and necklaces.
- Where only one can be worn, such as head pieces, choosing another replaces it.
- Choices are remembered for each outfit. **Start with this look next time** saves the outfit and accessories. Without it, the avatar starts in its original look.
- Switches that use special shaders are not supported yet. Their number is shown below the list.

### Length and size (VRChat avatars)
- Dials from the VRChat menu, such as hair length, appear below the accessories.
- **Default** returns to the look you exported.
- When you export from Unity, this needs U.N. Avatar Exporter 3.0.

### Keys and gestures
Assign keys, MIDI pads, or gestures made in front of your camera to outfits, expressions, particles, and moves in **Avatars → Keys and gestures**.
- Press **Assign**, then the key or pad you want. `Esc` stops. Press a key's label to remove it.
- They work while you are in a game or OBS.
- Use letters and digits together with `Ctrl` or `Alt`. `F1` to `F24` work alone.
- Within one avatar, a key changes one thing. If you assign a key that is already in use, it moves, and a message says what it no longer changes.
- If two avatars on stage use the same key, only one of them reacts.
- When a key does not work, **Some keys need a look** appears at the top. It shows which avatar reacts now, or that another app or Windows is using the key.
- **Particles** are hearts, stars, sparkles, and confetti. Each press throws them once around the avatar. They work with any avatar.

There are five **gestures**: a heart with both hands, a wave, a clap, a circle overhead, and crossed arms.
- They need U.N. Motion 2.0 with a camera, and its gesture setting turned on.
- Press **Assign** and the gestures appear below. Choose one.
- One gesture can have one outfit or expression, one kind of particles, and one move together. For example, making a heart can bring a smile and throw hearts.
- An expression changes only while you hold the gesture. Even a short one, such as a clap, shows it for 1.5 seconds.
- One-hand signs rest while you make a gesture you have assigned.

### Sway
Adjust hair, ears and clothes while watching the avatar in **Avatars → Sway**.
- At first everything sways as the avatar was made, for example with its PhysBone settings.
- Choose **How it feels**, or use the sliders in **Fine tuning**. Both scale the original settings, so differences between bones stay.
- A breeze shows the result of each change. Viewers see it too while you are live. Turn it off with the last switch on the page.

| Slider | Closest PhysBone setting |
| --- | --- |
| Swing time | Spring |
| Return | Pull |
| Follow the body | Immobile |
| Weight | Gravity |

### Keyboard (when not typing)
- `1` / `2` / `3`: Stage / Avatars / Settings
- `Tab`, `Enter`: move to the next control, press it. On a slider, use `←` `→`
- `Ctrl+S`: save changes to the avatar, even while you are typing
- `Esc`: dismiss a message
- While typing, `Ctrl+Z` undoes and `Ctrl+Y` redoes

### Framing
- The whole body is fitted automatically. Use **Face / Bust / Full body** on the stage to move closer.
- **Avatars → Look → Keep this framing**, then save, to start with the same framing next time.

### Move the camera
Use these over the avatar window.
- Right drag: turn around the avatar. Double-click the right button to face front again.
- Middle drag: shift the view. Double-click the middle button to undo the shift.
- Wheel: move closer or farther.

### Outline
- **Avatars → Look → Outline** draws a line around the avatar. You can choose its width and color.
- It works on a transparent background and on a plain color, and also in the picture sent to OBS.
- While it is on, the lines the model itself has are hidden. They return when you turn it off.

### Default receivers
- U.N. Motion (UNLink): `un-motion/frame`. On this PC it connects by itself to U.N. Motion 2.0 or later
- VMC: `0.0.0.0:39539`

### Receive from U.N. Motion on another PC
1. On the PC that sends motion, turn on sending to other PCs in U.N. Motion. It shows a 12-letter code.
2. On this PC, open **Avatars → Motion → Another PC**, press **Find PCs**, and choose the PC by name.
3. Enter the code, press **Connect**, and save.

- The first time you look for PCs, Windows may ask for permission to use the network. Allow private networks.
- If the PC is not found, you can enter the address shown in its U.N. Motion instead, such as `192.168.1.20:47447`.
- If nothing arrives, allow U.N. Motion to receive connections in the firewall of the sending PC.
- If the other U.N. Motion uses two or more inputs, choose the PC with **Find PCs** to receive all of them. After adding an input there, find and choose the PC again.
- If the address of the other PC changes, press **Find again** and choose it. The code is remembered.
- While another PC is chosen, motion from U.N. Motion on this PC is not received. Choose **This PC** to go back.
- Motion is sent encrypted. The code is not written in the avatar's settings but in `%APPDATA%\UN Avatar\motion-peers.json`. Do not give this file to others.
- If you find an older version of U.N. Motion, update it on the sending PC and search again. A code is required to connect to another PC.

### Leaning toward the camera and sideways
- When you move closer to the camera or to the side, the avatar moves the same way. This comes from U.N. Motion 2.0 and needs no setting in U.N. Avatar.
- Change the amount in U.N. Motion with **Leaning toward the camera and sideways**. At 0 the avatar stays in place.
- When U.N. Motion stops, the avatar returns to its place.

### Standing without motion
- After two seconds without motion, the avatar lowers its arms, breathes and blinks. When motion comes back, it follows at once.
- Parts that still receive motion are left alone. If only the face arrives, only the body and arms take this pose.
- If you chose a shape in **Arms at rest** under **Avatars → Motion**, the arms use that shape.
- To stop this, turn off **Stand naturally without motion** in the same place.

### Devices at hand (keyboard, mouse, gamepad)

Select **Devices at hand** at the top of **Motion** to jump to the controls. After enabling a device, select **Assign pause key** to set a shortcut.

![Motion after scrolling to the device controls](images/devices-en.png)

- Turn on what you want to show in **Devices at hand** under **Avatars → Motion**. The avatar's hands and fingers follow what you do. **Try it** shows how it looks.
- The mouse can also take the shape of a **trackball** with a large ball under the fingers. Either shape follows the mouse or trackball you use.
- At first, **Show other keys than yours** is on, so viewers cannot see what you type. They can still see how many keys you press, and when.
- Give a key under **Avatars → Keys and gestures** that stops following your input. Use it before you type a password.
- While a keyboard or a mouse is shown, your input is read even when you use other windows. The keys are never saved or sent.
- A hand the camera sees moves as you do. To use the devices all the time, turn on **Use the devices even while the camera sees your hands**. The same goes for arm motion received by VMC.
- Gamepads that Windows treats as Xbox controllers work. If you show both, the avatar holds what you used last.

### Poses and moves
- Select an avatar on the stage and use **Poses and moves** to **wave, bow, nod or cheer**. These work on every avatar.
- Add poses and dances saved as VRM animations (`.vrma`) with **Add VRMA files** under **Avatars → Motion**, or drop them on the window. They also move avatars made for VRChat.
- When a move ends, the avatar returns smoothly to your motion. Still poses, and moves with **Repeat until stopped** on, go on until you choose them again.
- If a move uses only the arms, the head and body keep following you.
- Give a move a key, a MIDI note or a two-hand gesture under **Avatars → Keys and gestures**. One gesture can show an expression, particles and a move together.
- Follow the terms given by whoever made the file.

### When two apps send motion
- For each of body, expressions, eyes, left hand, right hand and mouth, the one that started first is used. The other takes over after one second of silence. A camera for the body and a phone for the face work together.

### Putting away and bringing back
- **Put away** only takes the avatar off the list. Bring it back from **Put away** below the list. The model file is not deleted.
- **Go back to an earlier version**: pick a time under **Avatars → Basics → Earlier versions**. Nothing is final until you save, and you can still pick the version from before that save.
- **If the settings are damaged**: the app asks at startup whether to restore the last copy, and keeps the damaged file too. App settings come back from the last copy on their own.
- Copies kept: the latest 6, plus one a day for 10 earlier days.

### Files (Windows)
- Settings: `%APPDATA%\UN Avatar\settings.toml`
- Avatars: `%APPDATA%\UN Avatar\profiles\`
- Put away: `%APPDATA%\UN Avatar\deleted_profiles\`
- Copies: `%APPDATA%\UN Avatar\history\` (app settings) and `%APPDATA%\UN Avatar\profiles\history\` (avatars)
- Extra languages: `%LOCALAPPDATA%\UN Avatar\languages\`

### Updates and recovery
- **Settings → About → Updates** opens UNPackageManager to check, update, or restore versions.
- **Close and update** in UNPackageManager closes U.N. Avatar, including avatars on stage, then updates and opens it again. If you have unsaved changes, the app asks first.
- If an interrupted update marker (`.unpm-transaction`) remains, U.N. Avatar stops at startup and tells you so. Recover with standalone UNPackageManager.

</details>

Pictures: the avatar is Dr.USAGI. The outfits [Field Drape](https://booth.pm/ja/items/8362173) and LittleWriter are by [CYCR (Cyber Critter)](https://cybercritter.booth.pm/).
