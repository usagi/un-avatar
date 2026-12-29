# Put your VRChat avatar on stage

[日本語](vrc-avatar.ja.md) · [Manual](manual.en.md)

## Start in 3 steps

You do not need Unity. Use the `.unitypackage`, ZIP, or extracted folder just as you bought it.

1. **Drop the files**: drop the avatar and outfit files onto the U.N. Avatar window. If materials or textures come in a separate file, drop that too.
2. **Choose**: pick the avatar and as many outfits as you like. Original clothes that an outfit covers come off by themselves.
3. **Save and call**: choose where to put the `.unavatar` file. The avatar comes on stage wearing the outfit.

![Dressing screen](images/manual-dress.png)

Materials, PhysBone sway, expressions, and menu accessories come along. From then on, the `.unavatar` file is all you need.

### Stop partway

The bar at the bottom shows how far the reading or dressing is. Press **Cancel** to stop. If you stop while the outfits are being put on, your choices stay, and the file you were updating is unchanged. If you stop while added files are being read, you go back to how it was before you added them.

### Something sticks out or is missing

Pick the outfit under **Outfits** on the left and change **What comes off**. If the body looks too thin, turn on the items in **Body under the old clothes**. For hats and bags, **Wear it with every outfit** adds them to all outfits.

### Take the top and the shoes from different outfits

1. Pick the outfits, then press **Mix outfits** on the left.
2. Choose the **Outfits to use**, then set the head, upper body, waist, hands, and feet under **What to wear where**. For fine changes, use **Piece by piece** below.
3. Name it and press **Save and call**. It joins the outfits on stage, and you can give it a key.

![Mixed look screen](images/manual-dress-mix.png)

The original clothes that come off, and the shapes that slim the body under clothes, follow the pieces you choose.

### Add or remove outfits later

Press **Avatars → Basics → Change outfits**. Your last choices are still there. Change them and press **Update and call** to make the same file again. This needs the original `.unitypackage` files, so keep them. Your choices stay on this PC and are not stored in the `.unavatar` file.

### Use the look in Unity

For uploading to VRChat, or for finishing touches in Unity.

1. **Export**: when the look is ready, press **Export for Unity** and choose where to put the file.
2. **Get the project ready**: in an avatar project made with VCC, have lilToon and Modular Avatar, plus the avatar and outfits you used. If materials or textures come in a separate file, import that too.
3. **Import**: drop the exported `.unitypackage` into the project. Each outfit and mixed look becomes a prefab under **Assets → UN Avatar → the avatar's name**. Put one in a scene and upload it as usual.

A prefab only remembers how the avatar is dressed. Nothing you bought is inside. Export and import again to update the look. To make your own changes, right-click the prefab, choose **Create → Prefab Variant**, and edit that: it keeps your changes when you import again.

## Bring an avatar you changed in Unity

If you changed colors or clothes in a Unity project, use the exporter.

1. **Install the exporter**: press [Add to VCC](vcc://vpm/addRepo?url=https%3A%2F%2Fusagi.github.io%2Fun-avatar%2Fvcc%2Findex.json) and add **U.N. Avatar Unity Exporter** to your avatar project.
2. **Export**: in Unity, open **Tools → U.N. Avatar → Export .unavatar**. Set **Avatar Root** to your avatar and **Output** to where the file goes. Choose **Current to Base Only** in **Export Mode**, then press **Export**.
3. **Bring it on stage**: drop the `.unavatar` file onto the U.N. Avatar window.

If VCC does not open, paste the URL below into **Settings → Packages → Add Repository**. Existing subscribers can update without adding it again.

`https://usagi.github.io/un-avatar/vcc/index.json`

![Exporter controls: 1 menu, 2 avatar and output, 3 outfits and export](assets/v2-getting-started/exporter-workflow.svg)

The avatar stands on stage just as it looks in Unity, with its materials, PhysBone sway, expressions, and menu accessories.

### Register outfits in Unity

1. Choose **Wardrobe** in **Export Mode**.
2. Set up the original look in Unity and press **Capture Current As Base**.
3. Turn clothing objects on and off to make the next look, name it, and press **Capture Current As New Set**. Repeat for each outfit.
4. Press **Export**.

![Outfit controls: 1 original look, 2 outfits, 3 export](assets/v2-getting-started/exporter-wardrobe-sets.svg)

Outfits appear as pictures on the **Stage**. Assign them in **Avatars → Keys and gestures** to change with a key even during a game.

## FAQ

### Q1. The dials from my menu are missing
If you exported the avatar from Unity, export again with Exporter 3.0. Files from 2.4 and earlier do not say how a dial moves.

### Q2. It says something "cannot be shown correctly yet"
Switches that use special shaders are not supported yet. The other accessories still work.

### Q3. Colors or patterns are missing
If it says files were not found, add the separate "Material" or "Texture" package from the shop too. Otherwise the outfit uses a shader other than lilToon, and is drawn with only its shape and basic colors.

<details>
<summary>Details (what carries over, other ways to install, rights)</summary>

### What carries over

| In VRChat | In U.N. Avatar |
| --- | --- |
| lilToon materials | Drawn close to how VRChat shows them |
| PhysBones and colliders | Sway with the same settings. Adjust them in **Avatars → Sway** |
| Expressions | The faces the author made for hand signs are listed under **Expression** on the Stage. No hands needed |
| Expressions made with hand signs | Turn on **Avatars → Motion → Hand signs change the face**; the same shapes work as in VRChat |
| Constraints | Unity's Parent, Position, Rotation, Scale, Aim and Look At Constraints work the same way |
| Menu toggles | Listed under **Accessories** on the Stage, including ones that change colors or materials |
| Menu dials | Listed under **Length and size** on the Stage |
| Modular Avatar | Clothing setup, Object Toggle and Material Setter. Material Swap only when exported from Unity |
| Particles (Particle System) | Sparkles, footprints and the like move with the same settings. What does not show is listed [below](#particles) |
| Sounds, world-fixed effects | Not played, with a few exceptions |

- Menu items start from the same values as in VRChat.
- Two Axis and Four Axis Puppets are not supported.

### Hand signs

These work with a sender that tracks fingers, such as U.N. Motion. Show your hand to the camera and hold a shape for 0.1 to 0.3 seconds. The avatar's author chose which face each shape gives.

| Sign | Shape |
| --- | --- |
| Fist | All fingers closed |
| Open hand | Fingers straight and spread wide |
| Point | Only the index finger straight |
| Peace | Index and middle fingers straight |
| Rock 'n' roll | Index and little fingers straight |
| Finger gun | Thumb and index finger straight |
| Thumbs up | Only the thumb up |

- This is off at first, so that your face does not change by surprise during a stream.
- **Hand signs** on the Stage shows the shape being read.
- An expression chosen on the Stage or with a key wins over a hand sign.
- `.unavatar` files exported earlier work too. Only faces that keep moving, such as chewing, need a new export to move.
- Particles that a sign brings out appear too. Signs that bring out accessories without particles are not supported.

### Particles

If you exported the avatar from Unity, export again with Exporter 3.0 to include its particles. Avatars dressed straight from a `.unitypackage` have them from the start.

- Where they appear, color, size, rotation, noise, trails and particles born from particles follow the same settings as in Unity.
- Particles switched from the menu are listed under **Accessories** on the Stage.
- These settings do not work: particles from the surface of a mesh, custom solid shapes, collisions with the floor or body, particles that distort the background, and Multiply blending.

### Dressing without Unity

- Outfits without Modular Avatar work too, if their bones have the same names as the avatar's.
- Use outfits made for your avatar. Others will not fit the body.
- Anything that could not be carried over, such as Mesh Cutter or Scale Adjuster, is listed in **Avatars → Basics → What this file keeps**.

### Without VCC

In Unity, open **Window → Package Manager → Add package from git URL** and enter:

```text
https://github.com/usagi/un-avatar.git?path=/unity/un-avatar-unity-exporter#3.0.0
```

### Rights

A `.unavatar` file contains the shapes and textures of the avatar and its clothes. Follow their terms of use before giving it to anyone.

</details>
