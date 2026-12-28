using System.Collections.Generic;
using System.Linq;
using UnityEditor;
using UnityEngine;

namespace UNAvatar.UnityExporter
{
    // Particle systems, in the words that Unity saves them with. The settings are carried over whole, so that
    // a file need not be written again when the renderer learns to draw more of them.
    // crates/un-avatar-io-unity/src/particles.rs writes the same thing without Unity.
    public sealed partial class UNAvatarExporterWindow
    {
        private const int ParticleCurveSteps = 64;

        private static readonly string[] ParticleRendererFields =
        {
            "m_RenderMode", "m_SortMode", "m_SortingOrder", "m_SortingFudge", "m_MinParticleSize", "m_MaxParticleSize",
            "m_CameraVelocityScale", "m_VelocityScale", "m_LengthScale", "m_NormalDirection", "m_RenderAlignment",
            "m_Pivot", "m_Flip", "m_ApplyActiveColorSpace", "m_AllowRoll"
        };

        private static readonly string[] ParticleMaterialFloats =
        {
            "_EmissionEnabled", "_UseEmission", "_Mode", "_ColorMode", "_SrcBlend", "_DstBlend", "_BlendOp", "_Cutoff",
            "_Cull", "_ZWrite", "_FlipbookMode", "_DistortionEnabled", "_SoftParticlesEnabled"
        };

        private static readonly string[] ParticleMaterialColors = { "_Color", "_TintColor", "_EmissionColor" };

        private static readonly HashSet<string> BuiltInParticleMeshes =
            new HashSet<string> { "Cube", "Cylinder", "Sphere", "Capsule", "Plane", "Quad" };

        private static IEnumerable<Material> CollectParticleMaterials(GameObject root)
        {
            return root.GetComponentsInChildren<ParticleSystemRenderer>(true).SelectMany(r => r.sharedMaterials).Where(m => m != null);
        }

        private static List<object> BuildParticlesPayload(Transform root, IReadOnlyDictionary<Material, int> materials)
        {
            var result = new List<object>();
            foreach (var particles in root.GetComponentsInChildren<ParticleSystem>(true))
            {
                var renderer = particles.GetComponent<ParticleSystemRenderer>();
                if (renderer == null) continue;
                var system = ParticleFields(root, new SerializedObject(particles).GetIterator());
                foreach (var key in system.Keys.Where(k => k.StartsWith("m_", System.StringComparison.Ordinal)).ToList()) system.Remove(key);
                var drawn = new Dictionary<string, object>();
                var fields = new SerializedObject(renderer);
                foreach (var name in ParticleRendererFields)
                {
                    var field = fields.FindProperty(name);
                    if (field != null) drawn[name] = ParticleValue(root, field);
                }
                var mesh = renderer.mesh;
                var builtIn = mesh != null && BuiltInParticleMeshes.Contains(mesh.name) &&
                    AssetDatabase.GetAssetPath(mesh) == "Library/unity default resources";
                result.Add(new Dictionary<string, object>
                {
                    ["nodeId"] = WardrobeSnapshotCapture.NodeIdFor(root, particles.transform),
                    ["path"] = AnimationUtility.CalculateTransformPath(particles.transform, root),
                    ["enabled"] = renderer.enabled,
                    ["system"] = system,
                    ["renderer"] = drawn,
                    ["materials"] = renderer.sharedMaterials.Select(m => (object)ParticleLook(m, materials)).ToList(),
                    ["mesh"] = builtIn ? mesh.name : ""
                });
            }
            return result;
        }

        private static Dictionary<string, object> ParticleLook(Material material, IReadOnlyDictionary<Material, int> materials)
        {
            if (material == null || materials == null || !materials.TryGetValue(material, out var index)) return null;
            var look = new Dictionary<string, object>
            {
                ["material"] = index,
                ["shader"] = material.shader.name,
                ["queue"] = material.renderQueue
            };
            foreach (var name in ParticleMaterialFloats)
                if (material.HasProperty(name)) look[name] = material.GetFloat(name);
            foreach (var name in ParticleMaterialColors)
                if (material.HasProperty(name)) look[name] = ParticleColor(material.GetColor(name));
            if (material.HasProperty("_MainTex"))
            {
                var (scale, offset) = (material.GetTextureScale("_MainTex"), material.GetTextureOffset("_MainTex"));
                look["tiling"] = new[] { scale.x, scale.y, offset.x, offset.y };
            }
            return look;
        }

        private static float[] ParticleColor(Color c) => new[] { c.r, c.g, c.b, c.a };

        private static Dictionary<string, object> ParticleFields(Transform root, SerializedProperty parent)
        {
            var result = new Dictionary<string, object>();
            var child = parent.Copy();
            var end = parent.depth;
            for (var more = child.Next(true); more && child.depth > end; more = child.Next(false))
            {
                if (child.name == "serializedVersion") continue;
                // What is not in use would only make the file longer.
                if (child.propertyType == SerializedPropertyType.Generic && !child.isArray)
                {
                    var enabled = child.FindPropertyRelative("enabled");
                    if (enabled != null && !enabled.boolValue) continue;
                }
                result[child.name] = ParticleValue(root, child);
            }
            return result;
        }

        private static object ParticleValue(Transform root, SerializedProperty p)
        {
            switch (p.propertyType)
            {
                case SerializedPropertyType.Boolean: return p.boolValue ? 1 : 0;
                case SerializedPropertyType.Integer: return p.longValue;
                case SerializedPropertyType.LayerMask:
                case SerializedPropertyType.Enum: return p.intValue;
                case SerializedPropertyType.Float: return p.floatValue;
                case SerializedPropertyType.String: return p.stringValue;
                case SerializedPropertyType.Color: return ParticleColor(p.colorValue);
                case SerializedPropertyType.Vector2:
                    return new Dictionary<string, object> { ["x"] = p.vector2Value.x, ["y"] = p.vector2Value.y };
                case SerializedPropertyType.Vector3:
                    return new Dictionary<string, object> { ["x"] = p.vector3Value.x, ["y"] = p.vector3Value.y, ["z"] = p.vector3Value.z };
                case SerializedPropertyType.ObjectReference:
                    var target = p.objectReferenceValue is Component c ? c.transform : (p.objectReferenceValue as GameObject)?.transform;
                    return target != null && target.IsChildOf(root) ? WardrobeSnapshotCapture.NodeIdFor(root, target) : null;
                case SerializedPropertyType.Generic:
                    if (p.isArray) return Enumerable.Range(0, p.arraySize).Select(i => ParticleValue(root, p.GetArrayElementAtIndex(i))).ToList();
                    if (p.FindPropertyRelative("minMaxState") == null) return ParticleFields(root, p);
                    return p.FindPropertyRelative("maxGradient") != null ? ParticleGradient(p) : ParticleCurve(p);
                default: return null;
            }
        }

        private static List<object> ParticleSamples(System.Func<float, object> at)
        {
            return Enumerable.Range(0, ParticleCurveSteps + 1).Select(i => at(i / (float)ParticleCurveSteps)).ToList();
        }

        private static Dictionary<string, object> ParticleRange(string key, params object[] values)
        {
            return new Dictionary<string, object> { [key] = values.Length == 1 ? values[0] : values.ToList() };
        }

        private static object ParticleCurve(SerializedProperty p)
        {
            var scalar = p.FindPropertyRelative("scalar").floatValue;
            object Moving(string key)
            {
                var curve = p.FindPropertyRelative(key).animationCurveValue;
                return ParticleRange("curve", ParticleSamples(t => curve.Evaluate(t) * scalar));
            }
            switch (p.FindPropertyRelative("minMaxState").intValue)
            {
                case 1: return Moving("maxCurve");
                case 2: return ParticleRange("between", Moving("minCurve"), Moving("maxCurve"));
                case 3: return ParticleRange("between", p.FindPropertyRelative("minScalar").floatValue, scalar);
                default: return scalar;
            }
        }

        private static object ParticleGradient(SerializedProperty p)
        {
            object Moving(string key)
            {
                var gradient = p.FindPropertyRelative(key).gradientValue;
                return ParticleRange("curve", ParticleSamples(t => ParticleColor(gradient.Evaluate(t))));
            }
            object Plain(string key) => ParticleColor(p.FindPropertyRelative(key).colorValue);
            switch (p.FindPropertyRelative("minMaxState").intValue)
            {
                case 1: return Moving("maxGradient");
                case 2: return ParticleRange("between", Plain("minColor"), Plain("maxColor"));
                case 3: return ParticleRange("between", Moving("minGradient"), Moving("maxGradient"));
                case 4: return ParticleRange("any", Moving("maxGradient"));
                default: return Plain("maxColor");
            }
        }
    }
}
