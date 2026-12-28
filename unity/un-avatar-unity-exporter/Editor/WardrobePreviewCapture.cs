using System;
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using UnityEditor;
using UnityEngine;

namespace UNAvatar.UnityExporter
{
    internal sealed class WardrobePreviewCaptureOptions
    {
        public bool HighQualityRender;
        public bool AntiAliasing;

        public string RenderMode => HighQualityRender ? "high_quality_camera_render" : "standard_camera_render";
        public int AntiAliasingSamples => AntiAliasing ? 8 : 1;
    }

    internal static class WardrobePreviewCapture
    {
        private const int PreviewSize = 1024;
        private const float PreviewFovY = 52.6357f;
        private const float PreviewNear = 0.05f;
        private const float PreviewFar = 100.0f;
        private const int PreviewCaptureLayer = 31;
        private const int FramingSize = 256;
        /// How much of the picture the figure may fill. The rest stays empty so nothing touches the edge.
        private const float FramingFill = 0.9f;

        public static List<WardrobePreviewImageDraft> Capture(GameObject root)
        {
            return Capture(root, CalculateVisibleBounds(root), new WardrobePreviewCaptureOptions());
        }

        public static List<WardrobePreviewImageDraft> Capture(GameObject root, WardrobePreviewCaptureOptions options)
        {
            return Capture(root, CalculateVisibleBounds(root), options);
        }

        public static List<WardrobePreviewImageDraft> Capture(GameObject root, Bounds bounds)
        {
            return Capture(root, bounds, new WardrobePreviewCaptureOptions());
        }

        public static List<WardrobePreviewImageDraft> Capture(GameObject root, Bounds bounds, WardrobePreviewCaptureOptions options)
        {
            var result = new List<WardrobePreviewImageDraft>(5);
            if (root == null)
            {
                return result;
            }
            options = options ?? new WardrobePreviewCaptureOptions();

            if (bounds.size == Vector3.zero)
            {
                bounds = new Bounds(root.transform.position + Vector3.up, Vector3.one * 2.0f);
            }

            var center = bounds.center;
            var radius = Mathf.Max(bounds.extents.magnitude, 0.5f);
            var distance = radius / Mathf.Sin(PreviewFovY * Mathf.Deg2Rad * 0.5f);

            using (new WardrobePreviewLayerScope(root, PreviewCaptureLayer))
            {
                result.Add(CaptureView(root, "front", center + new Vector3(0.0f, radius * 0.08f, distance), center, Vector3.up, options));
                result.Add(CaptureView(root, "back", center + new Vector3(0.0f, radius * 0.08f, -distance), center, Vector3.up, options));
                result.Add(CaptureView(root, "side", center + new Vector3(distance, radius * 0.08f, 0.0f), center, Vector3.up, options));
                result.Add(CaptureView(root, "top", center + new Vector3(0.0f, distance, 0.0f), center, Vector3.back, options));
                result.Add(CaptureView(root, "threeQuarterTop", center + new Vector3(distance * 0.58f, distance * 0.48f, distance * 0.58f), center, Vector3.up, options));
                return result;
            }
        }

        public static WardrobePreviewImageDraft ClonePreview(WardrobePreviewImageDraft source)
        {
            if (source == null)
            {
                return null;
            }
            return new WardrobePreviewImageDraft
            {
                id = source.id,
                view = source.view,
                width = source.width,
                height = source.height,
                mimeType = source.mimeType,
                pixelFormat = source.pixelFormat,
                colorSpace = source.colorSpace,
                renderMode = source.renderMode,
                antiAliasingSamples = source.antiAliasingSamples,
                stateDigest = source.stateDigest,
                stateDetails = source.stateDetails != null ? new List<string>(source.stateDetails) : new List<string>(0),
                fovYDegrees = source.fovYDegrees,
                nearClip = source.nearClip,
                farClip = source.farClip,
                cameraPosition = source.cameraPosition,
                cameraRotationEuler = source.cameraRotationEuler,
                target = source.target,
                bufferView = source.bufferView,
                pngBytes = source.pngBytes != null ? (byte[])source.pngBytes.Clone() : Array.Empty<byte>()
            };
        }

        private static WardrobePreviewImageDraft CaptureView(
            GameObject root,
            string view,
            Vector3 position,
            Vector3 target,
            Vector3 up,
            WardrobePreviewCaptureOptions options)
        {
            var cameraObject = new GameObject("UNAvatar Wardrobe Preview Camera");
            cameraObject.hideFlags = HideFlags.HideAndDontSave;
            var camera = cameraObject.AddComponent<Camera>();
            var oldActive = RenderTexture.active;
            var renderTexture = RenderTexture.GetTemporary(
                PreviewSize,
                PreviewSize,
                24,
                RenderTextureFormat.ARGB32,
                RenderTextureReadWrite.sRGB,
                Mathf.Max(1, options.AntiAliasingSamples));
            try
            {
                camera.transform.position = position;
                camera.transform.LookAt(target, up);
                camera.fieldOfView = PreviewFovY;
                camera.nearClipPlane = PreviewNear;
                camera.farClipPlane = PreviewFar;
                camera.aspect = 1.0f;
                camera.allowHDR = options.HighQualityRender;
                camera.allowMSAA = options.AntiAliasing;
                camera.clearFlags = CameraClearFlags.SolidColor;
                camera.backgroundColor = new Color(0, 0, 0, 0);
                camera.cullingMask = 1 << PreviewCaptureLayer;
                target = FrameVisiblePixels(camera, target);
                camera.targetTexture = renderTexture;
                using (new WardrobePreviewQualityScope(options))
                {
                    camera.Render();
                }

                RenderTexture.active = renderTexture;
                var texture = new Texture2D(PreviewSize, PreviewSize, TextureFormat.RGBA32, false, false);
                try
                {
                    texture.ReadPixels(new Rect(0, 0, PreviewSize, PreviewSize), 0, 0);
                    texture.Apply(false, false);
                    return new WardrobePreviewImageDraft
                    {
                        id = view,
                        view = view,
                        width = PreviewSize,
                        height = PreviewSize,
                        mimeType = "image/png",
                        pixelFormat = "RGBA8",
                        colorSpace = "sRGB",
                        renderMode = options.RenderMode,
                        antiAliasingSamples = options.AntiAliasingSamples,
                        fovYDegrees = PreviewFovY,
                        nearClip = PreviewNear,
                        farClip = PreviewFar,
                        cameraPosition = camera.transform.position,
                        cameraRotationEuler = camera.transform.rotation.eulerAngles,
                        target = target,
                        pngBytes = RawRgbaPngEncoder.Encode(texture)
                    };
                }
                finally
                {
                    UnityEngine.Object.DestroyImmediate(texture);
                }
            }
            finally
            {
                camera.targetTexture = null;
                RenderTexture.active = oldActive;
                RenderTexture.ReleaseTemporary(renderTexture);
                UnityEngine.Object.DestroyImmediate(cameraObject);
            }
        }

        /// Renderer bounds are often far larger than what is drawn, so the framing is taken
        /// from a small test picture. The view direction never changes.
        private static Vector3 FrameVisiblePixels(Camera camera, Vector3 target)
        {
            var test = RenderTexture.GetTemporary(FramingSize, FramingSize, 24, RenderTextureFormat.ARGB32);
            var pixels = new Texture2D(FramingSize, FramingSize, TextureFormat.RGBA32, false, false);
            try
            {
                camera.targetTexture = test;
                // The size on screen is not exactly proportional to the distance, so the result is refined.
                for (var pass = 0; pass < 3; pass++)
                {
                    camera.Render();
                    RenderTexture.active = test;
                    pixels.ReadPixels(new Rect(0, 0, FramingSize, FramingSize), 0, 0);
                    if (!VisibleRect(pixels.GetPixels32(), out var seen))
                    {
                        break;
                    }
                    var transform = camera.transform;
                    var distance = Vector3.Distance(transform.position, target);
                    var half = distance * Mathf.Tan(PreviewFovY * Mathf.Deg2Rad * 0.5f);
                    var center = seen.center / FramingSize * 2.0f - Vector2.one;
                    target += transform.right * (center.x * half) + transform.up * (center.y * half);
                    var fill = Mathf.Max(seen.width, seen.height) / FramingSize;
                    transform.position = target - transform.forward * Mathf.Max(distance * fill / FramingFill, PreviewNear * 2.0f);
                }
            }
            finally
            {
                camera.targetTexture = null;
                RenderTexture.active = null;
                RenderTexture.ReleaseTemporary(test);
                UnityEngine.Object.DestroyImmediate(pixels);
            }
            return target;
        }

        private static bool VisibleRect(Color32[] pixels, out Rect rect)
        {
            int left = FramingSize, right = -1, bottom = FramingSize, top = -1;
            for (var i = 0; i < pixels.Length; i++)
            {
                if (pixels[i].a < 8) continue;
                var x = i % FramingSize;
                var y = i / FramingSize;
                left = Mathf.Min(left, x);
                right = Mathf.Max(right, x);
                bottom = Mathf.Min(bottom, y);
                top = Mathf.Max(top, y);
            }
            rect = right < 0 ? default : new Rect(left, bottom, right - left + 1, top - bottom + 1);
            return right >= 0;
        }

        private sealed class WardrobePreviewLayerScope : IDisposable
        {
            private readonly List<Transform> transforms;
            private readonly List<int> layers;

            public WardrobePreviewLayerScope(GameObject root, int layer)
            {
                var rootTransforms = root != null
                    ? root.GetComponentsInChildren<Transform>(true)
                    : Array.Empty<Transform>();
                transforms = new List<Transform>(rootTransforms.Length);
                layers = new List<int>(rootTransforms.Length);
                foreach (var transform in rootTransforms)
                {
                    transforms.Add(transform);
                    layers.Add(transform.gameObject.layer);
                }
                foreach (var transform in transforms)
                {
                    transform.gameObject.layer = layer;
                }
            }

            public void Dispose()
            {
                for (var i = 0; i < transforms.Count; i++)
                {
                    if (transforms[i] != null)
                    {
                        transforms[i].gameObject.layer = layers[i];
                    }
                }
            }
        }

        private sealed class WardrobePreviewQualityScope : IDisposable
        {
            private readonly bool applied;
            private readonly int oldAntiAliasing;
            private readonly int oldPixelLightCount;
            private readonly ShadowQuality oldShadows;
            private readonly ShadowResolution oldShadowResolution;
            private readonly ShadowProjection oldShadowProjection;
            private readonly float oldShadowDistance;
            private readonly float oldLodBias;
            private readonly int oldMaximumLodLevel;

            public WardrobePreviewQualityScope(WardrobePreviewCaptureOptions options)
            {
                options = options ?? new WardrobePreviewCaptureOptions();
                if (!options.HighQualityRender)
                {
                    return;
                }
                applied = true;
                oldAntiAliasing = QualitySettings.antiAliasing;
                oldPixelLightCount = QualitySettings.pixelLightCount;
                oldShadows = QualitySettings.shadows;
                oldShadowResolution = QualitySettings.shadowResolution;
                oldShadowProjection = QualitySettings.shadowProjection;
                oldShadowDistance = QualitySettings.shadowDistance;
                oldLodBias = QualitySettings.lodBias;
                oldMaximumLodLevel = QualitySettings.maximumLODLevel;

                QualitySettings.antiAliasing = options.AntiAliasing ? options.AntiAliasingSamples : 0;
                QualitySettings.pixelLightCount = Mathf.Max(QualitySettings.pixelLightCount, 8);
                QualitySettings.shadows = ShadowQuality.All;
                QualitySettings.shadowResolution = ShadowResolution.VeryHigh;
                QualitySettings.shadowProjection = ShadowProjection.StableFit;
                QualitySettings.shadowDistance = Mathf.Max(QualitySettings.shadowDistance, 100.0f);
                QualitySettings.lodBias = Mathf.Max(QualitySettings.lodBias, 2.0f);
                QualitySettings.maximumLODLevel = 0;
            }

            public void Dispose()
            {
                if (!applied)
                {
                    return;
                }
                QualitySettings.antiAliasing = oldAntiAliasing;
                QualitySettings.pixelLightCount = oldPixelLightCount;
                QualitySettings.shadows = oldShadows;
                QualitySettings.shadowResolution = oldShadowResolution;
                QualitySettings.shadowProjection = oldShadowProjection;
                QualitySettings.shadowDistance = oldShadowDistance;
                QualitySettings.lodBias = oldLodBias;
                QualitySettings.maximumLODLevel = oldMaximumLodLevel;
            }
        }

        public static Bounds CalculateVisibleBounds(GameObject root)
        {
            var hasBounds = false;
            var bounds = new Bounds(root.transform.position, Vector3.zero);
            foreach (var renderer in root.GetComponentsInChildren<Renderer>(true))
            {
                if (renderer == null || !renderer.enabled || !renderer.gameObject.activeInHierarchy)
                {
                    continue;
                }
                if (!hasBounds)
                {
                    bounds = renderer.bounds;
                    hasBounds = true;
                    continue;
                }
                bounds.Encapsulate(renderer.bounds);
            }
            return bounds;
        }
    }
}

