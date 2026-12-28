using System;
using System.Collections;
using System.Collections.Generic;
using UnityEditor;
using UnityEditor.Animations;
using UnityEngine;

namespace UNAvatar.UnityExporter
{
    public sealed partial class UNAvatarExporterWindow
    {
        private const int MaxAnimatorExportControllers = 64;
        // Avatars with many menu items pass 32 layers, and everything beyond the limit would vanish from the menu.
        private const int MaxAnimatorExportLayersPerController = 512;
        private const int MaxAnimatorExportStatesPerLayer = 192;

        /// Where each material went in the GLB being written.
        private IReadOnlyDictionary<Material, int> exportedMaterials;

        private Dictionary<string, object> BuildAnimatorPayload(GameObject root)
        {
            var controllers = new List<object>();
            var seen = new HashSet<int>();
            if (root != null)
            {
                var components = root.GetComponentsInChildren<Component>(true);
                AddVrcDescriptorAnimatorControllers(root.transform, components, controllers, seen);
                AddModularAvatarMergeAnimatorControllers(root.transform, components, controllers, seen);

                // Often the FX controller again. A controller is written once, so the descriptor must name it first.
                var rootAnimator = root.GetComponent<Animator>();
                if (rootAnimator != null)
                {
                    AddAnimatorControllerPayload(
                        root.transform,
                        rootAnimator.runtimeAnimatorController as AnimatorController,
                        "rootAnimator",
                        "",
                        controllers,
                        seen);
                }
            }

            return new Dictionary<string, object>
            {
                ["schemaVersion"] = "0.1-preview",
                ["controllerCount"] = controllers.Count,
                ["controllers"] = controllers,
                ["menuDefaults"] = MenuParameterDefaults(root),
                ["enabledActionIds"] = new List<object>()
            };
        }

        // The values the avatar starts with. VRChat applies these over the
        // controller's own defaults, so the menu cannot be shown correctly without them.
        private static Dictionary<string, object> MenuParameterDefaults(GameObject root)
        {
            var defaults = new Dictionary<string, object>();
            if (root == null)
            {
                return defaults;
            }
            var components = root.GetComponentsInChildren<Component>(true);
            foreach (var component in components)
            {
                if (component == null || component.GetType().Name != "ModularAvatarParameters" ||
                    !(ReadMember(component.GetType(), component, "parameters") is IEnumerable configs))
                {
                    continue;
                }
                foreach (var config in configs)
                {
                    if (config == null) continue;
                    var type = config.GetType();
                    // Menus and controllers are written with the name before remapping.
                    var name = ReadMember(type, config, "nameOrPrefix") as string;
                    if (string.IsNullOrEmpty(name) || true.Equals(ReadMember(type, config, "isPrefix")) ||
                        false.Equals(ReadMember(type, config, "hasExplicitDefaultValue")) && 0f.Equals(ReadMember(type, config, "defaultValue"))) continue;
                    defaults[name] = NumberToFloat(ReadMember(type, config, "defaultValue"), 0.0f);
                }
            }
            var descriptor = FirstVrcAvatarDescriptor(components);
            var asset = descriptor != null ? ReadMember(descriptor.GetType(), descriptor, "expressionParameters") : null;
            if (asset != null && ReadMember(asset.GetType(), asset, "parameters") is IEnumerable parameters)
            {
                foreach (var parameter in parameters)
                {
                    if (parameter == null) continue;
                    var name = ReadMember(parameter.GetType(), parameter, "name") as string;
                    if (!string.IsNullOrEmpty(name))
                    {
                        defaults[name] = NumberToFloat(ReadMember(parameter.GetType(), parameter, "defaultValue"), 0.0f);
                    }
                }
            }
            return defaults;
        }

        // Materials that only a menu switch puts on. The renderers do not hold
        // them at export time, so the mesh writer would never see them.
        private static List<Material> CollectAnimatorMaterials(GameObject root)
        {
            var found = new List<Material>();
            if (root == null)
            {
                return found;
            }
            var components = root.GetComponentsInChildren<Component>(true);
            var controllers = new HashSet<AnimatorController>();
            var descriptor = FirstVrcAvatarDescriptor(components);
            if (descriptor != null && ReadMember(descriptor.GetType(), descriptor, "baseAnimationLayers") is Array layers)
            {
                foreach (var layer in layers)
                {
                    if (layer != null && ReadMember(layer.GetType(), layer, "animatorController") is AnimatorController controller)
                    {
                        controllers.Add(controller);
                    }
                }
            }
            foreach (var component in components)
            {
                if (component != null && component.GetType().Name == "ModularAvatarMergeAnimator" &&
                    ReadMember(component.GetType(), component, "animator") is AnimatorController controller)
                {
                    controllers.Add(controller);
                }
            }
            var seen = new HashSet<Material>();
            void AddFrom(Component component, string list, string field)
            {
                if (!(ReadMember(component.GetType(), component, list) is IEnumerable entries)) return;
                foreach (var entry in entries)
                {
                    if (entry != null && ReadMember(entry.GetType(), entry, field) is Material material && material != null && seen.Add(material))
                    {
                        found.Add(material);
                    }
                }
            }
            foreach (var component in components)
            {
                if (component == null) continue;
                if (component.GetType().Name == "ModularAvatarMaterialSetter") AddFrom(component, "Objects", "Material");
                if (component.GetType().Name == "ModularAvatarMaterialSwap") AddFrom(component, "Swaps", "To");
            }
            foreach (var controller in controllers)
            {
                foreach (var clip in controller.animationClips)
                {
                    if (clip == null) continue;
                    foreach (var binding in AnimationUtility.GetObjectReferenceCurveBindings(clip))
                    {
                        if (!binding.propertyName.StartsWith("m_Materials.", StringComparison.Ordinal)) continue;
                        foreach (var key in AnimationUtility.GetObjectReferenceCurve(clip, binding))
                        {
                            if (key.value is Material material && seen.Add(material))
                            {
                                found.Add(material);
                            }
                        }
                    }
                }
            }
            return found;
        }

        private void AddModularAvatarMergeAnimatorControllers(
            Transform root,
            Component[] components,
            List<object> controllers,
            HashSet<int> seen)
        {
            if (components == null)
            {
                return;
            }
            foreach (var component in components)
            {
                if (component == null)
                {
                    continue;
                }
                var type = component.GetType();
                if (type.Name != "ModularAvatarMergeAnimator")
                {
                    continue;
                }
                if (component is Behaviour behaviour && !behaviour.enabled)
                {
                    continue;
                }
                var controller = ReadMember(type, component, "animator") as AnimatorController;
                if (controller == null)
                {
                    continue;
                }
                var layerType = ReadMember(type, component, "layerType")?.ToString() ?? "";
                var pathMode = ReadMember(type, component, "pathMode")?.ToString() ?? "";
                var targetPath = VariantExtractor.TransformPath(root, component.transform);
                var motionBasePath = string.Equals(pathMode, "Absolute", StringComparison.Ordinal)
                    ? ""
                    : ModularAvatarMergeAnimatorMotionBasePath(root, component);
                AddAnimatorControllerPayload(
                    root,
                    controller,
                    "modularAvatarMergeAnimator",
                    layerType,
                    controllers,
                    seen,
                    targetPath,
                    motionBasePath,
                    forceFirstLayerWeightOne: true,
                    allowDuplicateController: true);
            }
        }

        private static string ModularAvatarMergeAnimatorMotionBasePath(Transform root, Component component)
        {
            var relativePathRoot = ReadMember(component.GetType(), component, "relativePathRoot");
            if (relativePathRoot != null)
            {
                var directTarget = ReadMember(relativePathRoot.GetType(), relativePathRoot, "targetObject") as UnityEngine.Object;
                if (directTarget is Component targetComponent)
                {
                    var targetTransform = SafeComponentTransform(targetComponent);
                    if (targetTransform != null)
                    {
                        return VariantExtractor.TransformPath(root, targetTransform);
                    }
                }
                if (directTarget is GameObject targetGameObject)
                {
                    var targetTransform = SafeGameObjectTransform(targetGameObject);
                    if (targetTransform != null)
                    {
                        return VariantExtractor.TransformPath(root, targetTransform);
                    }
                }
                var referencePath = ReadMember(relativePathRoot.GetType(), relativePathRoot, "referencePath") as string;
                if (!string.IsNullOrEmpty(referencePath))
                {
                    return referencePath;
                }
            }
            return VariantExtractor.TransformPath(root, component.transform);
        }

        private static Transform SafeComponentTransform(Component component)
        {
            if (component == null)
            {
                return null;
            }
            try
            {
                return component.transform;
            }
            catch (MissingReferenceException)
            {
                return null;
            }
            catch (NullReferenceException)
            {
                return null;
            }
        }

        private static Transform SafeGameObjectTransform(GameObject gameObject)
        {
            if (gameObject == null)
            {
                return null;
            }
            try
            {
                return gameObject.transform;
            }
            catch (MissingReferenceException)
            {
                return null;
            }
            catch (NullReferenceException)
            {
                return null;
            }
        }

        private void AddVrcDescriptorAnimatorControllers(
            Transform root,
            Component[] components,
            List<object> controllers,
            HashSet<int> seen)
        {
            var descriptor = FirstVrcAvatarDescriptor(components);
            var baseLayers = descriptor != null ? ReadMember(descriptor.GetType(), descriptor, "baseAnimationLayers") as Array : null;
            if (baseLayers == null)
            {
                return;
            }
            foreach (var layer in baseLayers)
            {
                if (layer == null)
                {
                    continue;
                }
                var layerType = ReadMember(layer.GetType(), layer, "type")?.ToString() ?? "";
                var controller = ReadMember(layer.GetType(), layer, "animatorController") as AnimatorController;
                AddAnimatorControllerPayload(root, controller, "vrcDescriptor", layerType, controllers, seen);
            }
        }

        private void AddAnimatorControllerPayload(
            Transform root,
            AnimatorController controller,
            string source,
            string layerType,
            List<object> controllers,
            HashSet<int> seen,
            string sourceTargetPath = null,
            string motionBasePath = null,
            bool forceFirstLayerWeightOne = false,
            bool allowDuplicateController = false)
        {
            if (controllers.Count >= MaxAnimatorExportControllers)
            {
                return;
            }
            if (controller == null)
            {
                return;
            }
            if (!allowDuplicateController && !seen.Add(controller.GetInstanceID()))
            {
                return;
            }

            var parameters = new List<object>();
            foreach (var parameter in controller.parameters)
            {
                parameters.Add(new Dictionary<string, object>
                {
                    ["name"] = parameter.name ?? "",
                    ["type"] = parameter.type.ToString(),
                    ["defaultBool"] = parameter.defaultBool,
                    ["defaultFloat"] = parameter.defaultFloat,
                    ["defaultInt"] = parameter.defaultInt
                });
            }

            var layers = new List<object>();
            foreach (var layer in controller.layers)
            {
                if (layers.Count >= MaxAnimatorExportLayersPerController)
                {
                    break;
                }
                var layerDefaultWeight = forceFirstLayerWeightOne && layers.Count == 0 ? 1.0f : layer.defaultWeight;
                layers.Add(AnimatorLayerToJson(root, layer, layerDefaultWeight));
            }

            var json = UnityObjectReferenceHeaderToJson(controller);
            json["source"] = source ?? "";
            json["vrcLayerType"] = layerType ?? "";
            json["sourceTargetPath"] = sourceTargetPath ?? "";
            json["motionBasePath"] = motionBasePath ?? "";
            json["parameterCount"] = parameters.Count;
            json["parameters"] = parameters;
            json["layerCount"] = layers.Count;
            json["layers"] = layers;
            controllers.Add(json);
        }

        // Recognize only a reversible, instantaneous switch between an empty
        // state and an all-zero morph clip. Other gestures may share the layer.
        private static string VisemeResetState(AnimatorControllerLayer layer, float weight)
        {
            var machine = layer.stateMachine;
            if (machine == null || weight != 1f || layer.avatarMask != null || layer.syncedLayerIndex != -1 ||
                layer.blendingMode != AnimatorLayerBlendingMode.Override || machine.anyStateTransitions.Length != 0 ||
                machine.entryTransitions.Length != 0 || machine.stateMachines.Length != 0) return null;

            bool Switch(AnimatorStateTransition edge, bool speaking)
            {
                if (edge == null || edge.destinationState == null || edge.isExit || edge.hasExitTime ||
                    edge.mute || edge.solo || edge.duration != 0f || edge.conditions.Length != 1) return false;
                var c = edge.conditions[0];
                if (c.parameter != "Viseme") return false;
                return (c.mode == (speaking ? AnimatorConditionMode.NotEqual : AnimatorConditionMode.Equals) && c.threshold == 0f)
                    || (c.mode == (speaking ? AnimatorConditionMode.Greater : AnimatorConditionMode.Less) && c.threshold == 0.5f);
            }

            foreach (var child in machine.states)
            {
                var idle = child.state;
                if (idle.motion != null && (!(idle.motion is AnimationClip empty) || AnimationUtility.GetCurveBindings(empty).Length != 0 ||
                    AnimationUtility.GetObjectReferenceCurveBindings(empty).Length != 0)) continue;
                var edges = idle.transitions;
                if (edges.Length == 0 || !Switch(edges[0], true)) continue;
                var active = edges[0].destinationState;
                var back = active.transitions;
                if (machine.defaultState != idle && machine.defaultState != active) continue;
                if (back.Length != 1 || !Switch(back[0], false) || back[0].destinationState != idle ||
                    !(active.motion is AnimationClip clip) || AnimationUtility.GetObjectReferenceCurveBindings(clip).Length != 0) continue;
                var curves = AnimationUtility.GetCurveBindings(clip);
                if (curves.Length == 0) continue;
                foreach (var curve in curves)
                {
                    if (curve.type != typeof(SkinnedMeshRenderer) || !curve.propertyName.StartsWith("blendShape.", StringComparison.Ordinal)
                        || !AnimatorCurveConstantValue(AnimationUtility.GetEditorCurve(clip, curve), out var value) || value != 0f)
                        return null;
                }
                return active.name;
            }
            return null;
        }

        // Timed idle -> eligibility check -> eyelid clip -> idle. No crossfades,
        // state behaviours on the cycle, or inferred timing for unknown graphs.
        private static object BlinkCycle(Transform root, AnimatorControllerLayer layer, float weight)
        {
            var machine = layer.stateMachine;
            if (machine == null || layer.name.IndexOf("blink", StringComparison.OrdinalIgnoreCase) < 0 ||
                weight != 1f || layer.avatarMask != null || layer.syncedLayerIndex != -1 ||
                layer.blendingMode != AnimatorLayerBlendingMode.Override || machine.entryTransitions.Length != 0 ||
                machine.stateMachines.Length != 0) return null;

            bool Plain(AnimatorState s) => s != null && s.speed == 1f && !s.speedParameterActive &&
                !s.timeParameterActive && !s.cycleOffsetParameterActive && s.cycleOffset == 0f && s.behaviours.Length == 0;
            bool Instant(AnimatorStateTransition t) => !t.mute && !t.solo && !t.isExit && t.destinationState != null &&
                t.duration == 0f && t.offset == 0f;
            bool Empty(AnimatorState s) => Plain(s) && s.motion is AnimationClip clip && clip.empty && clip.length > 0f;
            var idle = machine.defaultState;
            if (!Empty(idle) || idle.transitions.Length != 1) return null;
            var wait = idle.transitions[0];
            var check = wait.destinationState;
            if (!Instant(wait) || !wait.hasExitTime || !Empty(check)) return null;
            var edges = check.transitions;
            if (edges.Length < 2 || !Instant(edges[0]) || !edges[0].hasExitTime || edges[0].destinationState != idle) return null;
            var active = edges[1].destinationState;
            if (!Plain(active) || active.transitions.Length != 1 || !(active.motion is AnimationClip blink) ||
                blink.length <= 0f || blink.length > 10f || AnimationUtility.GetObjectReferenceCurveBindings(blink).Length != 0) return null;
            var back = active.transitions[0];
            if (!Instant(back) || !back.hasExitTime || back.exitTime != 1f || back.destinationState != idle) return null;
            if (wait.exitTime <= 0f || edges[0].exitTime <= 0f) return null;
            var inputs = new HashSet<string>();
            foreach (var edge in new[] { wait, back })
                foreach (var condition in edge.conditions) inputs.Add(condition.parameter);
            foreach (var edge in edges)
                foreach (var condition in edge.conditions) inputs.Add(condition.parameter);
            foreach (var edge in machine.anyStateTransitions)
                foreach (var condition in edge.conditions) inputs.Add(condition.parameter);
            var defaults = new Dictionary<string, object>();
            var descriptor = FirstVrcAvatarDescriptor(root.GetComponents<Component>());
            object Field(object obj, string key) => obj == null ? null : ReadMember(obj.GetType(), obj, key);
            if (Field(Field(descriptor, "expressionParameters"), "parameters") is Array parameters)
                foreach (var p in parameters)
                    if (Field(p, "name") is string name && inputs.Contains(name) && Field(p, "defaultValue") is float value)
                        defaults[name] = value;
            var gates = new List<object>();
            for (int i = 1; i < edges.Length; i++)
            {
                var edge = edges[i];
                if (!Instant(edge) || edge.hasExitTime || edge.destinationState != active || edge.conditions.Length == 0) return null;
                gates.Add(AnimatorTransitionToJson(edge));
            }
            var blockers = new List<object>();
            foreach (var edge in machine.anyStateTransitions)
            {
                if (!Instant(edge) || edge.hasExitTime || edge.conditions.Length == 0 || edge.destinationState == active) return null;
                blockers.Add(AnimatorTransitionToJson(edge));
            }
            var curves = new List<object>();
            var eyelids = new List<object>();
            foreach (var binding in AnimationUtility.GetCurveBindings(blink))
            {
                if (binding.type != typeof(SkinnedMeshRenderer) || !binding.propertyName.StartsWith("blendShape.", StringComparison.Ordinal)
                    || string.IsNullOrEmpty(binding.path) || curves.Count >= 64) return null;
                var curve = AnimationUtility.GetEditorCurve(blink, binding);
                var samples = new float[Mathf.CeilToInt(blink.length * 60f) + 1];
                for (int i = 0; i < samples.Length; i++) samples[i] = curve.Evaluate(i / 60f) * 0.01f;
                // A lid goes from open to closed and back; do not claim arbitrary eye effects.
                var shape = binding.propertyName.Substring("blendShape.".Length);
                if ((shape.IndexOf("blink", StringComparison.OrdinalIgnoreCase) >= 0 ||
                     shape.IndexOf("close", StringComparison.OrdinalIgnoreCase) >= 0) &&
                    Mathf.Abs(samples[0]) < 0.001f && Mathf.Abs(samples[samples.Length - 1]) < 0.001f &&
                    Array.Exists(samples, sample => sample >= 0.9f)) eyelids.Add(shape);
                curves.Add(new Dictionary<string, object> { ["path"] = binding.path, ["propertyName"] = binding.propertyName, ["samples"] = samples });
            }
            if (eyelids.Count == 0) return null;
            return new Dictionary<string, object> {
                ["wait"] = wait.exitTime * idle.motion.averageDuration, ["window"] = edges[0].exitTime * check.motion.averageDuration,
                ["waitEdge"] = AnimatorTransitionToJson(wait), ["retryEdge"] = AnimatorTransitionToJson(edges[0]),
                ["backEdge"] = AnimatorTransitionToJson(back), ["defaults"] = defaults,
                ["eyelids"] = eyelids, ["gates"] = gates, ["blockers"] = blockers, ["curves"] = curves
            };
        }

        private Dictionary<string, object> AnimatorLayerToJson(Transform root, AnimatorControllerLayer layer, float defaultWeight)
        {
            var states = new List<object>();
            var anyStateTransitions = new List<object>();
            if (layer.stateMachine != null)
            {
                AddAnimatorStateMachineStates(root, layer.stateMachine, "", states, anyStateTransitions);
            }
            var anyStateDestinationNames = new HashSet<string>();
            foreach (var transitionObject in anyStateTransitions)
            {
                if (transitionObject is Dictionary<string, object> transition &&
                    transition.TryGetValue("destinationState", out var destination) &&
                    destination is string destinationName &&
                    !string.IsNullOrEmpty(destinationName))
                {
                    anyStateDestinationNames.Add(destinationName);
                }
            }
            if (anyStateDestinationNames.Count > 0)
            {
                states.RemoveAll(stateObject =>
                {
                    if (stateObject is not Dictionary<string, object> state ||
                        !state.TryGetValue("name", out var name) ||
                        name is not string stateName)
                    {
                        return true;
                    }
                    return !anyStateDestinationNames.Contains(stateName);
                });
            }
            if (states.Count > MaxAnimatorExportStatesPerLayer)
            {
                states.RemoveRange(MaxAnimatorExportStatesPerLayer, states.Count - MaxAnimatorExportStatesPerLayer);
            }
            var entryTransitions = new List<object>();
            if (layer.stateMachine != null)
            {
                foreach (var entry in layer.stateMachine.entryTransitions)
                {
                    entryTransitions.Add(AnimatorTransitionToJson(entry));
                }
            }
            return new Dictionary<string, object>
            {
                ["name"] = layer.name ?? "",
                ["defaultWeight"] = defaultWeight,
                ["transformLoop"] = TransformLoop(layer, defaultWeight),
                ["visemeResetState"] = VisemeResetState(layer, defaultWeight),
                ["blinkCycle"] = BlinkCycle(root, layer, defaultWeight),
                ["defaultState"] = layer.stateMachine != null && layer.stateMachine.defaultState != null
                    ? layer.stateMachine.defaultState.name : null,
                ["stateCount"] = states.Count,
                ["states"] = states,
                ["anyStateTransitionCount"] = anyStateTransitions.Count,
                ["anyStateTransitions"] = anyStateTransitions,
                ["entryTransitions"] = entryTransitions
            };
        }

        // Only unconditional, full-weight accessory loops. Keep transform curves
        // separate from action bindings so they never become menu actions.
        private static object TransformLoop(AnimatorControllerLayer layer, float weight)
        {
            var machine = layer.stateMachine;
            if (machine == null || machine.states.Length != 1 || machine.stateMachines.Length != 0 ||
                machine.anyStateTransitions.Length != 0 || machine.entryTransitions.Length != 0 ||
                layer.avatarMask != null || layer.syncedLayerIndex >= 0 || weight != 1f ||
                layer.blendingMode != AnimatorLayerBlendingMode.Override) return null;
            var state = machine.defaultState;
            if (state == null || state.transitions.Length != 0 || state.speed != 1f ||
                state.speedParameterActive || state.timeParameterActive || state.mirror || state.mirrorParameterActive ||
                state.cycleOffset != 0 || state.cycleOffsetParameterActive ||
                state.motion is not AnimationClip clip || !clip.isLooping || !(clip.length > 0 && clip.length <= 60)) return null;

            var groups = new Dictionary<string, Dictionary<string, AnimationCurve>>();
            foreach (var binding in AnimationUtility.GetCurveBindings(clip))
            {
                if (binding.type != typeof(Transform) || string.IsNullOrEmpty(binding.path)) continue;
                if (!groups.TryGetValue(binding.path, out var curves))
                    groups[binding.path] = curves = new Dictionary<string, AnimationCurve>();
                curves[binding.propertyName] = AnimationUtility.GetEditorCurve(clip, binding);
            }
            var tracks = new List<object>();
            int frames = Mathf.CeilToInt(clip.length * 60);
            foreach (var pair in groups)
            {
                foreach (var channel in new[] { "m_LocalPosition", "localEulerAnglesRaw", "m_LocalRotation" })
                {
                    var curves = pair.Value;
                    if (!curves.TryGetValue(channel + ".x", out var x) ||
                        !curves.TryGetValue(channel + ".y", out var y) ||
                        !curves.TryGetValue(channel + ".z", out var z)) continue;
                    AnimationCurve w = null;
                    if (channel == "m_LocalRotation" && (curves.ContainsKey("localEulerAnglesRaw.x") || !curves.TryGetValue(channel + ".w", out w))) continue;
                    var samples = new List<float[]>();
                    bool position = channel == "m_LocalPosition";
                    for (int i = 0; i <= frames; i++)
                    {
                        float t = clip.length * i / frames;
                        var v = new Vector3(x.Evaluate(t), y.Evaluate(t), z.Evaluate(t));
                        if (position) samples.Add(new[] { -v.x, v.y, v.z });
                        else
                        {
                            var q = w == null ? Quaternion.Euler(v) : new Quaternion(v.x, v.y, v.z, w.Evaluate(t)).normalized;
                            samples.Add(new[] { q.x, -q.y, -q.z, q.w });
                        }
                    }
                    tracks.Add(new Dictionary<string, object> {
                        ["path"] = pair.Key, ["channel"] = position ? "translation" : "rotation", ["samples"] = samples
                    });
                }
            }
            return tracks.Count == 0 ? null : new Dictionary<string, object> {
                ["seconds"] = clip.length, ["tracks"] = tracks
            };
        }

        private void AddAnimatorStateMachineStates(
            Transform root,
            AnimatorStateMachine stateMachine,
            string path,
            List<object> states,
            List<object> anyStateTransitions)
        {
            foreach (var transition in stateMachine.anyStateTransitions)
            {
                anyStateTransitions.Add(AnimatorTransitionToJson(transition));
            }
            foreach (var child in stateMachine.states)
            {
                if (states.Count >= MaxAnimatorExportStatesPerLayer)
                {
                    break;
                }
                if (child.state == null)
                {
                    continue;
                }
                var statePath = string.IsNullOrEmpty(path) ? child.state.name : path + "/" + child.state.name;
                states.Add(AnimatorStateToJson(root, child.state, statePath));
            }
            foreach (var childMachine in stateMachine.stateMachines)
            {
                if (states.Count >= MaxAnimatorExportStatesPerLayer)
                {
                    break;
                }
                if (childMachine.stateMachine == null)
                {
                    continue;
                }
                var childPath = string.IsNullOrEmpty(path) ? childMachine.stateMachine.name : path + "/" + childMachine.stateMachine.name;
                AddAnimatorStateMachineStates(root, childMachine.stateMachine, childPath, states, anyStateTransitions);
            }
        }

        private Dictionary<string, object> AnimatorStateToJson(Transform root, AnimatorState state, string statePath)
        {
            var transitions = new List<object>();
            foreach (var transition in state.transitions)
            {
                transitions.Add(AnimatorTransitionToJson(transition));
            }
            var json = new Dictionary<string, object>
            {
                ["name"] = state.name ?? "",
                ["path"] = statePath ?? "",
                ["motion"] = AnimatorMotionToJson(root, state.motion, 0),
                ["transitionCount"] = transitions.Count,
                ["transitions"] = transitions
            };
            foreach (var behaviour in state.behaviours)
            {
                // Who moves the eyelids while VRChat is in this state.
                if (behaviour == null) continue;
                var eyes = ReadMember(behaviour.GetType(), behaviour, "trackingEyes")?.ToString();
                if (eyes == "Tracking" || eyes == "Animation")
                {
                    json["trackingEyes"] = eyes;
                    break;
                }
            }
            // A dial scrubs the clip: the menu value is the normalized time.
            if (state.timeParameterActive && !string.IsNullOrEmpty(state.timeParameter))
            {
                json["timeParameter"] = state.timeParameter;
                if (state.motion is AnimationClip dial)
                {
                    json["timeCurves"] = AnimatorTimeCurves(dial);
                }
            }
            else if (state.motion is AnimationClip clip)
            {
                var play = AnimatorPlayCurves(clip, state.speed);
                if (play != null) json["playCurves"] = play;
            }
            return json;
        }

        // A face that moves while it is shown, such as chewing.
        private static object AnimatorPlayCurves(AnimationClip clip, float speed)
        {
            if (speed <= 0f || clip.length <= 0f || clip.length > 10f) return null;
            var count = Mathf.Max(1, Mathf.CeilToInt(clip.length * 30f));
            var curves = new List<object>();
            foreach (var binding in AnimationUtility.GetCurveBindings(clip))
            {
                if (!binding.propertyName.StartsWith("blendShape.", StringComparison.Ordinal)) continue;
                var curve = AnimationUtility.GetEditorCurve(clip, binding);
                if (curve == null || curve.length == 0 || AnimatorCurveConstantValue(curve, out _)) continue;
                var samples = new float[count + 1];
                for (var i = 0; i <= count; i++) samples[i] = curve.Evaluate(clip.length * i / count);
                var json = AnimatorBindingHeaderToJson(binding);
                json["samples"] = samples;
                curves.Add(json);
            }
            return curves.Count == 0 ? null : new Dictionary<string, object> {
                ["seconds"] = clip.length / speed, ["loop"] = clip.isLooping, ["curves"] = curves
            };
        }

        private static List<object> AnimatorTimeCurves(AnimationClip clip)
        {
            const int steps = 60;
            var curves = new List<object>();
            foreach (var binding in AnimationUtility.GetCurveBindings(clip))
            {
                if (!IsAnimatorActionCurveBinding(binding)) continue;
                var curve = AnimationUtility.GetEditorCurve(clip, binding);
                if (curve == null || curve.length == 0) continue;
                // Two samples are enough for a value the dial never moves.
                var count = AnimatorCurveConstantValue(curve, out _) ? 1 : steps;
                var samples = new float[count + 1];
                for (var i = 0; i <= count; i++)
                {
                    samples[i] = curve.Evaluate(clip.length * i / count);
                }
                var json = AnimatorBindingHeaderToJson(binding);
                json["samples"] = samples;
                curves.Add(json);
            }
            return curves;
        }

        private object AnimatorMotionToJson(Transform root, Motion motion, int depth)
        {
            if (motion == null || depth > 4)
            {
                return null;
            }
            if (motion is AnimationClip clip)
            {
                return AnimatorClipToJson(root, clip);
            }
            if (motion is BlendTree blendTree)
            {
                var children = new List<object>();
                foreach (var child in blendTree.children)
                {
                    var childJson = AnimatorMotionToJson(root, child.motion, depth + 1);
                    if (childJson is Dictionary<string, object> childObject)
                    {
                        childObject["threshold"] = child.threshold;
                        childObject["position"] = new Dictionary<string, object>
                        {
                            ["x"] = child.position.x,
                            ["y"] = child.position.y
                        };
                        childObject["timeScale"] = child.timeScale;
                        childObject["directBlendParameter"] = child.directBlendParameter ?? "";
                    }
                    children.Add(childJson);
                }
                var json = UnityObjectReferenceHeaderToJson(blendTree);
                json["motionType"] = "BlendTree";
                json["blendType"] = blendTree.blendType.ToString();
                json["blendParameter"] = blendTree.blendParameter ?? "";
                json["blendParameterY"] = blendTree.blendParameterY ?? "";
                json["childCount"] = children.Count;
                json["children"] = children;
                return json;
            }
            var fallback = UnityObjectReferenceHeaderToJson(motion);
            fallback["motionType"] = motion.GetType().Name;
            return fallback;
        }

        // Sample the imported linear mask without changing its Read/Write flag.
        private static int[] ParticleMask(Texture texture)
        {
            const int n = 65;
            var old = RenderTexture.active;
            var rt = RenderTexture.GetTemporary(n, n, 0, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear);
            var image = new Texture2D(n, n, TextureFormat.RGBA32, false, true);
            try
            {
                Graphics.Blit(texture, rt);
                RenderTexture.active = rt;
                image.ReadPixels(new Rect(0, 0, n, n), 0, 0, false);
                var pixels = image.GetPixels32();
                var result = new int[pixels.Length];
                for (int i = 0; i < pixels.Length; i++) result[i] = pixels[i].r;
                return result;
            }
            finally
            {
                RenderTexture.active = old;
                RenderTexture.ReleaseTemporary(rt);
                UnityEngine.Object.DestroyImmediate(image);
            }
        }

        // Supported subset: animated distance emission from a spherical,
        // world-space billboard system with a zero-offset parent blend.
        private static List<object> ParticleProfiles(Transform root)
        {
            var profiles = new List<object>();
            foreach (var ps in root.GetComponentsInChildren<ParticleSystem>(true))
            {
                var main = ps.main;
                var shape = ps.shape;
                var pc = ps.GetComponent<UnityEngine.Animations.ParentConstraint>();
                var renderer = ps.GetComponent<ParticleSystemRenderer>();
                var mat = renderer != null ? renderer.sharedMaterial : null;
                if (!ps.emission.enabled || !main.playOnAwake || main.simulationSpace != ParticleSystemSimulationSpace.World ||
                    main.scalingMode != ParticleSystemScalingMode.Local || !shape.enabled || shape.shapeType != ParticleSystemShapeType.Sphere ||
                    shape.radiusThickness != 1f || shape.position != Vector3.zero || shape.scale != Vector3.one ||
                    main.startSpeed.mode != ParticleSystemCurveMode.Constant || main.startSize.mode != ParticleSystemCurveMode.Constant ||
                    main.startLifetime.constantMin != main.startLifetime.constantMax || main.gravityModifierMultiplier != 0f ||
                    ps.velocityOverLifetime.enabled || ps.noise.enabled || ps.collision.enabled || ps.emission.burstCount != 0 ||
                    pc == null || !pc.enabled || !pc.constraintActive || pc.weight != 1f || pc.sourceCount < 1 || pc.sourceCount > 8 ||
                    mat == null || !renderer.enabled || renderer.renderMode != ParticleSystemRenderMode.Billboard ||
                    !mat.HasProperty("_UseEmission") || mat.GetFloat("_UseEmission") < 0.5f || !mat.HasProperty("_EmissionColor"))
                    continue;
                var sources = new List<string>();
                for (int i = 0; i < pc.sourceCount; i++)
                {
                    var t = pc.GetSource(i).sourceTransform;
                    if (t == null || !t.IsChildOf(root) || pc.GetTranslationOffset(i) != Vector3.zero) break;
                    sources.Add(AnimationUtility.CalculateTransformPath(t, root));
                }
                if (sources.Count != pc.sourceCount) continue;
                if (!mat.HasProperty("_AlphaMaskMode") || mat.GetFloat("_AlphaMaskMode") != 1f ||
                    !mat.HasProperty("_AlphaMask") || mat.GetTexture("_AlphaMask") == null ||
                    !mat.shader.name.Contains("lilToon") || !mat.HasProperty("_EmissionBlendMode") ||
                    mat.GetFloat("_EmissionBlendMode") != 1f) continue;
                if (!mat.HasProperty("_EmissionBlendMask") || mat.GetTexture("_AlphaMask") != mat.GetTexture("_EmissionBlendMask") ||
                    mat.GetTexture("_MainTex") != null || mat.GetTexture("_EmissionMap") != null ||
                    main.simulationSpeed != 1f || main.startSize3D || ps.sizeOverLifetime.separateAxes) continue;
                var color = mat.color.linear;
                var emission = mat.GetColor("_EmissionColor") * mat.GetFloat("_EmissionBlend");
                var sizes = new List<float>();
                for (int i = 0; i <= 60; i++)
                {
                    float t = i / 60f;
                    float size = main.startSize.constant * (ps.sizeOverLifetime.enabled ? ps.sizeOverLifetime.size.Evaluate(t) : 1f);
                    sizes.Add(size);
                }
                profiles.Add(new Dictionary<string,object> {
                    ["path"] = AnimationUtility.CalculateTransformPath(ps.transform, root), ["sources"] = sources,
                    ["limit"] = main.maxParticles, ["lifetime"] = main.startLifetime.constantMax,
                    ["speed"] = main.startSpeed.constant, ["radius"] = shape.radius, ["sizes"] = sizes,
                    ["color"] = new[] { color.r, color.g, color.b, color.a },
                    ["emission"] = new[] { emission.r, emission.g, emission.b },
                    ["mask"] = ParticleMask(mat.GetTexture("_AlphaMask"))
                });
            }
            return profiles;
        }

        private static List<object> DistanceEmitterTracks(AnimationClip clip)
        {
            var tracks = new List<object>();
            if (clip.length <= 0 || clip.length > 10f) return tracks;
            var bindings = AnimationUtility.GetCurveBindings(clip);
            foreach (var b in bindings)
            {
                if (b.type != typeof(ParticleSystem) || b.propertyName != "EmissionModule.rateOverDistance.scalar") continue;
                var curves = new Dictionary<string, AnimationCurve>();
                foreach (var k in bindings)
                    if (k.path == b.path) curves[k.propertyName] = AnimationUtility.GetEditorCurve(clip, k);
                if (!curves.ContainsKey("m_IsActive") || !curves.ContainsKey("m_LocalScale.x")) continue;
                var frames = new List<float[]>();
                for (int i = 0; i <= Mathf.CeilToInt(clip.length * 60); i++)
                {
                    float t = i / 60f;
                    float Eval(string name) => curves.TryGetValue(name, out var curve) ? curve.Evaluate(t) : 0f;
                    if (Eval("EmissionModule.rateOverTime.scalar") != 0f || Eval("EmissionModule.rateOverTime.minScalar") != 0f ||
                        Eval("m_LocalScale.x") != Eval("m_LocalScale.y") || Eval("m_LocalScale.x") != Eval("m_LocalScale.z")) break;
                    var values = new List<float> { Eval("m_IsActive"), Eval(b.propertyName), Eval("m_LocalScale.x") };
                    for (int j = 0; j < 8; j++)
                    {
                        var key = "m_Sources.Array.data[" + j + "].weight";
                        if (!curves.ContainsKey(key)) break;
                        values.Add(Eval(key));
                    }
                    frames.Add(values.ToArray());
                }
                if (frames.Count == Mathf.CeilToInt(clip.length * 60) + 1)
                    tracks.Add(new Dictionary<string,object> { ["path"] = b.path, ["frames"] = frames });
            }
            return tracks;
        }

        private Dictionary<string, object> AnimatorClipToJson(Transform root, AnimationClip clip)
        {
            // Facial clips commonly reset hundreds of morphs before setting the
            // active expression. Preserve every supported binding, including zero
            // values; truncation can drop the expression or leave old morphs active.
            var curveBindings = new List<object>();
            foreach (var binding in AnimationUtility.GetCurveBindings(clip))
            {
                if (!IsAnimatorActionCurveBinding(binding))
                {
                    continue;
                }
                var curve = AnimationUtility.GetEditorCurve(clip, binding);
                curveBindings.Add(AnimatorCurveBindingToJson(binding, curve));
            }

            var objectBindings = new List<object>();
            foreach (var binding in AnimationUtility.GetObjectReferenceCurveBindings(clip))
            {
                if (!IsAnimatorActionObjectReferenceBinding(binding))
                {
                    continue;
                }
                var keyframes = AnimationUtility.GetObjectReferenceCurve(clip, binding);
                objectBindings.Add(AnimatorObjectReferenceBindingToJson(binding, keyframes));
            }

            var json = UnityObjectReferenceHeaderToJson(clip);
            json["motionType"] = "AnimationClip";
            json["length"] = clip.length;
            var emitters = DistanceEmitterTracks(clip);
            if (emitters.Count > 0) json["distanceEmitters"] = emitters;
            json["curveBindingCount"] = curveBindings.Count;
            json["curveBindings"] = curveBindings;
            json["objectReferenceBindingCount"] = objectBindings.Count;
            json["objectReferenceBindings"] = objectBindings;
            return json;
        }

        private static bool IsAnimatorActionCurveBinding(EditorCurveBinding binding)
        {
            var propertyName = binding.propertyName ?? "";
            if (propertyName == "m_IsActive" || propertyName == "m_Enabled")
            {
                return true;
            }
            if (propertyName.StartsWith("blendShape.", StringComparison.Ordinal))
            {
                return true;
            }
            return propertyName.StartsWith("material.", StringComparison.Ordinal) ||
                propertyName.StartsWith("m_Materials.", StringComparison.Ordinal);
        }

        private static bool IsAnimatorActionObjectReferenceBinding(EditorCurveBinding binding)
        {
            var propertyName = binding.propertyName ?? "";
            return propertyName.StartsWith("m_Materials.", StringComparison.Ordinal) ||
                propertyName.StartsWith("material.", StringComparison.Ordinal);
        }

        private static Dictionary<string, object> AnimatorCurveBindingToJson(EditorCurveBinding binding, AnimationCurve curve)
        {
            var json = AnimatorBindingHeaderToJson(binding);
            json["keyCount"] = curve != null && curve.keys != null ? curve.keys.Length : 0;
            if (curve != null && curve.keys != null && curve.keys.Length > 0)
            {
                var first = curve.keys[0];
                var last = curve.keys[curve.keys.Length - 1];
                json["firstValue"] = first.value;
                json["lastValue"] = last.value;
                if (AnimatorCurveConstantValue(curve, out var constant))
                {
                    json["constantValue"] = constant;
                }
                else if (binding.type == typeof(GameObject) && binding.propertyName == "m_IsActive")
                {
                    var keys = new List<object>();
                    foreach (var key in curve.keys)
                    {
                        keys.Add(new Dictionary<string, object> { ["time"] = key.time, ["visible"] = key.value > 0.5f });
                    }
                    json["visibilityKeys"] = keys;
                }
                else if (binding.propertyName == "material._DissolveParams.z" &&
                    typeof(Renderer).IsAssignableFrom(binding.type) && last.time > 0 && last.time <= 60f)
                {
                    // Bake Unity's weighted tangents with its own evaluator. Keep time
                    // relative to clip entry, including a delayed first key.
                    var samples = new float[Mathf.CeilToInt(last.time * 60f) + 1];
                    for (int i = 0; i < samples.Length; i++)
                        samples[i] = curve.Evaluate(Mathf.Min(i / 60f, last.time));
                    json["dissolveSamples60Hz"] = samples;
                }
            }
            return json;
        }

        private Dictionary<string, object> AnimatorObjectReferenceBindingToJson(
            EditorCurveBinding binding,
            ObjectReferenceKeyframe[] keyframes)
        {
            var json = AnimatorBindingHeaderToJson(binding);
            json["keyCount"] = keyframes != null ? keyframes.Length : 0;
            if (keyframes != null && keyframes.Length > 0)
            {
                json["firstValue"] = keyframes[0].value != null ? UnityObjectReferenceHeaderToJson(keyframes[0].value) : null;
                json["lastValue"] = keyframes[keyframes.Length - 1].value != null
                    ? UnityObjectReferenceHeaderToJson(keyframes[keyframes.Length - 1].value)
                    : null;
                if (keyframes[keyframes.Length - 1].value is Material material && exportedMaterials != null &&
                    exportedMaterials.TryGetValue(material, out var materialIndex))
                {
                    json["lastMaterial"] = materialIndex;
                }
            }
            return json;
        }

        private static Dictionary<string, object> AnimatorBindingHeaderToJson(EditorCurveBinding binding)
        {
            return new Dictionary<string, object>
            {
                ["path"] = binding.path ?? "",
                ["propertyName"] = binding.propertyName ?? "",
                ["type"] = binding.type != null ? binding.type.FullName ?? binding.type.Name : "",
                ["isPPtrCurve"] = binding.isPPtrCurve
            };
        }

        private static bool AnimatorCurveConstantValue(AnimationCurve curve, out float value)
        {
            value = 0.0f;
            if (curve == null || curve.keys == null || curve.keys.Length == 0)
            {
                return false;
            }
            value = curve.keys[0].value;
            for (var i = 1; i < curve.keys.Length; i++)
            {
                if (Mathf.Abs(curve.keys[i].value - value) > 0.0001f)
                {
                    return false;
                }
                // 同じ値のキーの間でも、傾きがあれば膨らむ。無限の傾きは段。
                float slopeOut = curve.keys[i - 1].outTangent, slopeIn = curve.keys[i].inTangent;
                if (!float.IsInfinity(slopeOut) && !float.IsInfinity(slopeIn) &&
                    (Mathf.Abs(slopeOut) > 0.0001f || Mathf.Abs(slopeIn) > 0.0001f))
                {
                    return false;
                }
            }
            return true;
        }

        private static Dictionary<string, object> AnimatorTransitionToJson(AnimatorTransitionBase transition)
        {
            var conditions = new List<object>();
            foreach (var condition in transition.conditions)
            {
                conditions.Add(new Dictionary<string, object>
                {
                    ["parameter"] = condition.parameter ?? "",
                    ["mode"] = condition.mode.ToString(),
                    ["threshold"] = condition.threshold
                });
            }
            var result = new Dictionary<string, object>
            {
                ["name"] = transition.name ?? "",
                ["destinationState"] = transition.destinationState != null ? transition.destinationState.name ?? "" : "",
                ["destinationStateMachine"] = transition.destinationStateMachine != null ? transition.destinationStateMachine.name ?? "" : "",
                ["isExit"] = transition.isExit,
                ["conditionCount"] = conditions.Count,
                ["conditions"] = conditions
            };
            if (transition is AnimatorStateTransition state)
            {
                result["duration"] = state.duration;
                result["hasFixedDuration"] = state.hasFixedDuration;
                result["hasExitTime"] = state.hasExitTime;
                result["interruptionSource"] = state.interruptionSource.ToString();
                result["canTransitionToSelf"] = state.canTransitionToSelf;
                result["mute"] = state.mute;
                result["solo"] = state.solo;
            }
            return result;
        }
    }
}
