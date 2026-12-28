<script lang="ts">
	import { Mic, RefreshCw } from "lucide-svelte";
	import { lipSyncLabel } from "./lipSyncLabel";
	import { locale } from "svelte-i18n";
	import type { MotionSetting, ProfileSettingValue } from "./profileTypes";
	import ProfileToggleField from "./ProfileToggleField.svelte";

	export let setting: MotionSetting;
	export let busy = false;
	export let status: string | null;
	export let listInputs: () => Promise<string[]>;
	export let onUpdateSettingValue: (field: string, value: ProfileSettingValue) => void | Promise<void>;

	let devices: string[] = [];
	let loading = false;
	let error = "";
	let gain = setting.lip_sync_gain ?? 1;
	$: gain = setting.lip_sync_gain ?? 1;
	$: ja = $locale?.startsWith("ja") ?? true;
	$: monitor = status ? lipSyncLabel(status, ja) : (ja ? "起動後に入力を確認" : "Start avatar to monitor");
	$: current = setting.lip_sync_device ?? "";
	$: choices = [...new Set([...(current ? [current] : []), ...devices])];

	async function refresh() {
		if (loading) return;
		loading = true;
		error = "";
		try {
			devices = await listInputs();
		} catch (cause) {
			error = String(cause);
		} finally {
			loading = false;
		}
	}
</script>

<div class="mic-input">
	<div class="mic-heading">
		<Mic size={18} aria-hidden="true" />
		<ProfileToggleField label={ja ? "UNA のマイクでリップシンク" : "Use UNA’s local microphone"}
			checked={setting.lip_sync_enabled} disabled={busy}
			onChange={(checked) => onUpdateSettingValue("lip_sync.enabled", checked)} />
		{#if setting.lip_sync_enabled || status}
			<strong>{monitor}</strong>
		{/if}
	</div>
	<p>{ja ? "マイクだけで口を動かすなら、このスイッチをオンにして話してください。音声は端末内で解析し、録音・送信しません。" : "To animate the mouth with this microphone, turn it on and speak. Audio is processed locally, with no recording or transmission."}</p>
    <div class="mic-controls">
		<label>
			{ja ? "入力機器" : "Input device"}
			<select value={current} disabled={busy} onfocus={() => { if (!devices.length) void refresh(); }}
				onchange={(e) => onUpdateSettingValue("lip_sync.device", e.currentTarget.value)}>
				<option value="">{ja ? "システムの既定の入力" : "System default input"}</option>
				{#each choices as name}
					<option value={name} disabled={devices.filter((v) => v === name).length > 1}>{name}</option>
				{/each}
			</select>
		</label>
		<button type="button" disabled={loading || busy} onclick={refresh}>
			<RefreshCw size={14} aria-hidden="true" />{ja ? "機器を取得" : "List devices"}
		</button>
		<label>
			{ja ? "感度" : "Sensitivity"}　×{gain.toFixed(1)}
			<input type="range" min="0.1" max="4" step="0.1" disabled={busy} bind:value={gain}
				onchange={(e) => onUpdateSettingValue("lip_sync.gain", e.currentTarget.valueAsNumber)} />
		</label>
	</div>
	{#if error}<p role="alert">{error}</p>{/if}
	<details>
		<summary>{ja ? "PerfectSync・UNM・VAC と併用するには" : "Using PerfectSync, UNM or VAC"}</summary>
		<p>{ja ? "iPhone の iFacialMocap は UNM で受信し、UNA に送ります。顎の入力（PerfectSync など）が優先されます。途切れると VAC の自動口形、UNM のマイク、UNA のマイクの順に切り替わります。" : "Receive iFacialMocap from your iPhone in UNM and forward it to UNA. Jaw tracking (including PerfectSync) takes priority, followed by VAC auto visemes, the UNM microphone and the UNA microphone."}</p>
		<p>{ja ? "UNM のマイクを使う場合は、UNA のマイクをオフにします。下の UNMF/Z でマイクの送信先 ID を受信 ID に指定し、別のトラッキングも使う場合は ＋ でもう一つ ID を追加します。" : "For UNM, leave the UNA microphone off. Enter the microphone output ID as a receiver ID under UNMF/Z below. Use + to add a separate tracking ID if needed."}</p>
		<p>{ja ? "VAC の TTS: Speak では、Lip-sync UNMF/Z Base Key を受信 ID に合わせ、Lip-sync Expression に viseme:auto を指定します。" : "In VAC’s TTS: Speak, match Lip-sync UNMF/Z Base Key to the receiver ID and set Lip-sync Expression to viseme:auto."}</p>
	</details>
</div>

<style>
	.mic-input { padding: 14px; border: 1px solid #8294b355; border-radius: 12px; margin-block: 10px; }
	.mic-heading, .mic-controls, button { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
	.mic-controls { align-items: end; margin-block: 12px; }
	label { display: grid; gap: 6px; flex: 1 1 155px; min-width: 0; }
	label:first-child { flex: 2 1 230px; }
	select, input { width: 100%; min-width: 0; }
	input { min-height: 32px; }
	button { min-height: 34px; }
	strong { margin-left: auto; font-size: .9em; overflow-wrap: anywhere; }
	summary { cursor: pointer; font-size: .9em; padding-block: 4px; }
	p { margin: 8px 0 0; line-height: 1.6; font-size: .88em; opacity: .85; }
</style>
