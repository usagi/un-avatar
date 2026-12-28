# Humanoid Retarget Basis Notes

This note fixes the current UNMotion -> Humanoid node basis contract used by
`crates/un-avatar-skeleton/src/humanoid_retarget.rs`.

`cargo xtask retarget-audit` is the CPU-side regression probe for this contract.
It imports the real `target/tmp/model1.vrm`, VRM1 fixture, and
`target/tmp/mizuki-split.unavatar`, applies the same UNMotion samples, and
compares Humanoid successor world axes without launching the renderer.

## Target Basis

| target document | importer/exporter basis | root normalization | rotation conversion for body/root | translation conversion |
| --- | --- | --- | --- | --- |
| VRM0 | legacy VRM0 glTF | scene roots are premultiplied by Y 180 deg in `normalize_scene_basis_for_vrm` | `(-x, -y, z, w)` | `(x, y, -z)` |
| VRM1 | VRM1 / glTF | none | `(x, -y, -z, w)` | `(-x, y, z)` |
| `.unavatar` | Unity local TRS exported as glTF: position `(-x, y, z)`, rotation `(x, -y, -z, w)` | none | `(x, -y, -z, w)` for Humanoid body/root | `(-x, y, z)` |

VRM0 and VRM1 can disagree in local space for the same UNMotion sample. They
must agree after root/basis normalization in world space. This is covered by
`unmotion_left_upper_arm_matches_vrm0_vrm1_and_equivalent_unavatar_world_axis`
and the arm-raise regression
`unavatar_unmotion_upper_arm_raise_matches_vrm1_world_axis`.

## `.unavatar` Limb Axis Adapter

Unity/VRC avatars may have Humanoid limb transforms whose local child chain uses
`+Y`, while UNMotion limb samples are produced against canonical axes. The
adapter is only for `.unavatar` Humanoid body limb bones:

| bone group | canonical source axis after `.unavatar` target-basis conversion |
| --- | --- |
| LeftShoulder / LeftUpperArm / LeftLowerArm / LeftHand | `+X` |
| RightShoulder / RightUpperArm / RightLowerArm / RightHand | `-X` |
| LeftUpperLeg / LeftLowerLeg / RightUpperLeg / RightLowerLeg | `-Y` |
| LeftFoot / RightFoot | `+Z` |

The model-side rest bone axis is not raw `child.translation`. It is
`rest_rotation * child.translation` in the bone parent space. The chosen child
must be the Humanoid successor (`Shoulder -> UpperArm -> LowerArm -> Hand` and
`UpperLeg -> LowerLeg -> Foot -> Toes`) when available. For `Hand` the middle
proximal finger is used as the palm-forward successor, and for `Foot` a direct
child whose normalized name contains `toe` is preferred when the Humanoid Toes
bone is absent. Arbitrary first child is wrong for VRC avatars where shoulder
ribbons, sleeve helper bones, hand frills, leg frills, or other decoration bones
can precede the actual Humanoid chain. The adapter first rotates the model rest
axis onto the canonical source axis, then applies the already
target-basis-converted sample. This is not a coordinate-frame conjugation:
`inverse(adapter) * sample_rotation * adapter` turns a `.unavatar` `+Y` arm raise
into a 90 degree sideways rotation. The resulting parent-space delta is
converted back to the glTF local node space:

```text
target_axis = rest_rotation * child_translation
adapter = rotation_arc(target_axis, canonical_source_axis)
parent_space_delta = sample_rotation * adapter
local_delta = inverse(rest_rotation) * parent_space_delta * rest_rotation
node_rotation = rest_rotation * local_delta
```

## VMC Bone Rotations

VMC senders describe each Humanoid bone as a delta from a T-pose whose bones
have no orientation of their own, so the delta is in body axes. `.unavatar` and
VRM1 bones may carry a rest orientation. For `CoordinateSpace::Vmc` the
converted rotation is therefore moved into the bone's own axes, for body, wrist
and finger bones of every target document:

```text
local_delta = inverse(rest_world) * converted_rotation * rest_world
node_rotation = rest_rotation * local_delta
```

For VRM0, `rest_world` excludes the Y 180 deg root premultiplication, because
the conversion table is in the axes before it. Bones without a rest orientation
give the same result as applying the rotation directly. A model whose rest pose
is not a T-pose keeps that offset. The regression test is
`vmc_pose_does_not_depend_on_rest_bone_orientation`.

## Hand And Finger Caveat

Body `LeftHand` / `RightHand` owns the hand bone when present and uses the same
`.unavatar` limb axis adapter as the arm chain. `HandMotion.wrist` must not
overwrite it in the same frame. If a frame has no body `LeftHand` / `RightHand`
sample and the fallback `HandMotion.wrist` path is used, the wrist rotation is
adapted with the same side-specific hand axis as the body hand bone.

UNMF 2 writes the body, the wrists and the fingers in the same axes, so typed
finger joints use the same quaternion conversion as the body on every format.
UNMF 1 wrote the fingers with x and y negated; `decode_frame_v1` of
`un-motion-frame-zenoh` puts that right before a frame reaches the retargeter.
On `.unavatar`, a rest-axis adapter then maps the actual finger child axis,
commonly `+Y` in Unity/VRC exports, onto the canonical side axis
(`left = +X`, `right = -X`).

Thumb joints are not the same as the four long fingers. UNMotion typed
`HandMotion` emits thumb flexion as yaw, and proximal CMC yaw already includes
the UNMotion rest-open / spread term. The `.unavatar` adapter must not remove
that term, and must not bend the thumb onto its child axis, or the small yaw of
an open hand becomes a visible curl. `cargo xtask retarget-audit` compares
`model1.vrm`, a VRM1 fixture, and `mizuki-split.unavatar` for the same samples.
Parent joint basis deltas remain diagnostic output because different avatar
rest thumb poses are not expected to share the same world basis.

## Root Position

The root is the scene root that holds the hips, or the first root when there are
no hips. Its position is written in scene axes: the avatar faces +Z and its right
is -X for VRM 0, VRM 1 and `.unavatar` alike.

A root position in `ShoulderWidth` is an offset from the usual seat, sent by
U.N. Motion. It always moves the avatar, scaled by the distance between the upper
arm joints. Positions in other units move the root only with
`apply_vmc_root_translation`. When the offset stops arriving for 0.3 s, it returns
to 0 in 1 s, and it is followed again in 0.3 s (`lean.rs`).

## Several Senders

Each part (body, expressions, `face.head`, eyes, each hand, each kind of mouth)
follows one sender: the first that measured it, until it has been silent for a
second. Streams with the same `sender_id` are one sender and are layered. The
renderer applies this in `senders.rs` before playback, so joints and
expressions never alternate between two senders. A head or hand bone of the
body goes before `face.head` and `HandMotion.wrist`.

## Eyes

`gaze.rs` lets one source move each eye: `eyes`, else the eye bone, else the
`eyeLook` expressions. The angle in `eyes` is that of the person's eye. It is
scaled to the `lookAt` range of a VRM, or to 15 degrees sideways and 10 up and
down at a 30 degree look when the avatar does not say. A VRM whose `lookAt` type
is `expression` gets `lookLeft` / `lookRight` / `lookUp` / `lookDown` instead of
turned bones. `overrideLookAt` of a VRM 1.0 expression stops the bones as well
as those expressions.

## Runtime Cache Boundary

Retargeting still has format-specific code in `humanoid_retarget.rs`; this is
not the final architecture. The current cleanup boundary is
`RetargetFrameContext` plus `RetargetRestCache`. `RetargetFrameContext` carries
the per-frame motion coordinate space, target basis, and optional rest cache so
body, hand, finger, and face-head retargeting do not pass those pieces around as
separate ad hoc arguments.

For `.unavatar + UNMotion` frames, `UnavatarRetargetAdapter` owns the compiled
format-specific adapter data. Its `RetargetRestCache` stores rest local
rotations/translations, rest-parent indices, and rest-world rotations, and its
node-index rest axis table stores the adapter target axes. Other formats do not
build this adapter. This removes per-bone recomputation of rest `Mat4`
decomposition, `scene_parent_indices`, and `scene_world_matrices` from the
`.unavatar` limb/finger adapters and makes the future split clearer:

- import / model-compile layer: derive rest topology, rest-world rotations, and
  source-format basis adapters
- runtime layer: apply UNMotion to compiled canonical Humanoid data without
  rediscovering model topology

The next structural step is to move `TargetHumanoidBasis` and the
`.unavatar`-only adapter decisions into a compiled model-retarget context rather
than looking at the original document format during every frame application.
`HumanoidRetargetContext` is that first compiled context. The renderer builds it
when motion receivers are started, next to the immutable rest-node snapshot, and
then calls `apply_un_motion_frame_to_document_with_context` for each pending
motion frame. It owns `RuntimeRetargetData`, the compiled runtime lookup bundle
for profile keys, root/base-node bindings, body/finger node bindings, and
expression name matching. This keeps the legacy `apply_un_motion_frame_to_document_with_rest`
API available for tests and tools while avoiding repeated target-basis detection
and repeated `.unavatar` rest-cache construction in the renderer hot path.
Renderer state keeps the immutable rest-node snapshot and
`HumanoidRetargetContext` together as one motion retarget runtime, so frame
application cannot accidentally mix a context with a different rest snapshot.
The renderer only builds that runtime for documents that have both a scene and a
Humanoid profile; non-Humanoid documents do not keep an unused retarget context.
It also stores root base TRS and per-node base TRS inside body/hand bindings, so
the renderer hot path can write rest-relative local transforms without
decomposing each rest node matrix again or keeping a duplicate base-transform
map for every Humanoid node.
Root application also reads that compiled root binding before falling back to
legacy rest/current-node decomposition.
It also precomputes normalized Humanoid profile keys so fallback key matching
does not scan and normalize the whole profile for every bone and finger lookup.
Body Humanoid bone node bindings are also compiled into a fixed bone-index
array with each node's base TRS, so body pose application does not resolve
profile strings, scan node binding lists, or look up base transforms for each
received bone sample.
Body, face-head, and hand-wrist application share the node-index transform path;
only compatibility fallback paths resolve profile strings or base transforms at
runtime.
Expression preset name matching is also compiled into exact-casefold and
normalized lookup tables, avoiding catalog scans for each PerfectSync sample.
Those lookup tables store preset indices into a single preset-name vector rather
than duplicating preset strings in both maps.
Runtime expression application uses those compiled tables only; changing the
catalog requires rebuilding the retarget context.
Typed finger profile keys are static table lookups, not `format!` allocations,
so the per-frame hand path does not allocate strings for each finger segment.
The context also stores finger segment node bindings, including successor node
indices and base TRS, in fixed left/right x finger x segment arrays. Runtime
hand application therefore no longer resolves finger profile keys, successor
profile keys, base transforms, or map lookups for each finger joint.
For `.unavatar + UNMotion`, body limb and typed finger adapters use the
compiled adapter's single node-index lookup instead of rediscovering Humanoid
successors or first-child fallback axes for every frame.
The adapter stores those rest axes as a sorted node-index table rather than a
tree map; duplicate resolution happens only while compiling the context.
