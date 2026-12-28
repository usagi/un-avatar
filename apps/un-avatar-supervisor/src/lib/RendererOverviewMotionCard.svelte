<script lang="ts">
	import { lipSyncLabel } from "./lipSyncLabel";
	import { _, locale } from "svelte-i18n";
	import { runtimeMetric } from "./formatting";
	import type { MotionLabelData } from "./profileLabels";
	import { localizedMotionLabel } from "./profileStageSummary";
	import type { RendererOverviewMotionStatus } from "./rendererTypes";

	export let renderer: MotionLabelData;
	export let runtimeStatus: RendererOverviewMotionStatus | null;
	export let onReviewMotion: (() => void) | undefined = undefined;
</script>

<section class="renderer-info-card">
	<div class="renderer-info-card-heading">
		<h3>{$_("renderers.details.motion_card")}</h3>
		<span>{localizedMotionLabel(renderer, $_)}</span>
	</div>
	{#if !runtimeStatus?.connected}
		<p>{$_("renderers.details.motion_unknown")}</p>
	{:else}
		{#if runtimeStatus.lip_sync_status}
			<p><strong>{$_("renderers.details.mouth")}</strong>　{lipSyncLabel(runtimeStatus.lip_sync_status, $locale?.startsWith("ja") ?? true)}</p>
		{/if}
	{/if}
	{#if runtimeStatus?.connected && runtimeStatus.unmotion_zenoh_enabled}
		{#if runtimeStatus.unmotion_zenoh_received_fps == null}
			<p>{$_("renderers.details.receive_measuring")}</p>
		{:else if runtimeStatus.unmotion_zenoh_received_fps === 0}
			<p>{$_(runtimeStatus.unmotion_zenoh_received_frames > 0 ? "renderers.details.receive_idle" : "renderers.details.receive_wait")}</p>
		{/if}
		<dl class="renderer-card-kv">
			<dt>{$_("renderers.details.motion_unmfz")}</dt>
			<dd>
				{$_("renderers.details.motion_received", {
					values: {
						frames: runtimeStatus.unmotion_zenoh_received_frames,
						fps: runtimeMetric(runtimeStatus.unmotion_zenoh_received_fps),
					},
				})}
				/
				{$_("renderers.details.motion_applied", {
					values: {
						frames: runtimeStatus.motion_applied_frames,
						fps: runtimeMetric(runtimeStatus.motion_applied_fps),
					},
				})}
			</dd>
		</dl>
		{#if runtimeStatus.unmotion_zenoh_received_fps === 0}
			<p>{$_("renderers.details.receive_check")}</p>
		{:else if (runtimeStatus.unmotion_zenoh_received_fps ?? 0) > 0 && runtimeStatus.motion_applied_fps === 0}
			<p>{$_("renderers.details.receive_unapplied")}</p>
		{/if}
	{:else if runtimeStatus?.connected}
		<p>{$_("renderers.details.receive_off")}</p>
	{/if}
	{#if onReviewMotion}
		<button type="button" onclick={onReviewMotion}>{$_("renderers.details.receive_settings")}</button>
	{/if}
</section>
