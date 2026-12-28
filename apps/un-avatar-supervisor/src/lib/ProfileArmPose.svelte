<script lang="ts">
	import { locale } from "svelte-i18n";
	import type { MotionSetting, ProfileSettingValue } from "./profileTypes";
	export let setting: MotionSetting;
	export let busy = false;
	export let onUpdateSettingValue: (field: string, value: ProfileSettingValue) => void | Promise<void>;
	$: ja = $locale?.startsWith("ja");
	const axes = ["height", "depth", "width", "elbow", "pitch", "roll"] as const;
	$: labels = ja
		? ["高さ", "前後", "左右の間隔", "肘の開き", "手首の上下", "手のひらの傾き"]
		: ["Height", "Reach", "Spacing", "Elbow spread", "Wrist pitch", "Palm roll"];
	$: ends = ja
		? [
				["低く", "高く"],
				["手前", "奥"],
				["狭く", "広く"],
				["閉じる", "開く"],
				["下げる", "上げる"],
				["水平側", "内向き"],
			]
		: [
				["Lower", "Higher"],
				["Near", "Far"],
				["Narrow", "Wide"],
				["In", "Out"],
				["Down", "Up"],
				["Flatter", "Inward"],
			];
	let values = [0, 0, 0, 0, 0, 0];
	$: values = [
		setting.arm_pose_height,
		setting.arm_pose_depth,
		setting.arm_pose_width,
		setting.arm_pose_elbow,
		setting.arm_pose_pitch,
		setting.arm_pose_roll,
	];
</script>

<div class="pose">
	<label class="mode"
		><strong>{ja ? "腕の基本姿勢" : "Arm pose"}</strong>
		<select
			disabled={busy}
			value={setting.arm_pose_mode}
			on:change={(e) => onUpdateSettingValue("arm_pose.mode", e.currentTarget.value)}
		>
			<option value="off">{ja ? "オフ（入力のまま）" : "Off (as received)"}</option>
			<option value="desk">{ja ? "キーボード＋マウス" : "Keyboard + mouse"}</option>
			<option value="gamepad">{ja ? "ゲームパッド" : "Gamepad"}</option>
		</select></label
	>
	<p>
		{ja
			? "顔だけを撮るときの手の位置を選べます。腕の動きが届くと、その側は自動で追従します。"
			: "Choose a resting pose for face-only capture. Each arm follows tracking when available."}
	</p>
	{#if setting.arm_pose_mode !== "off"}
		<div class="axes">
			{#each axes as axis, i}
				<div>
					<label
						><span>{labels[i]} <b>{values[i] > 0 ? "+" : ""}{values[i]}{i < 3 ? "%" : "°"}</b></span>
						<input
							type="range"
							min="-20"
							max="20"
							step="1"
							disabled={busy}
							bind:value={values[i]}
							aria-label={labels[i]}
							on:change={(e) => onUpdateSettingValue("arm_pose." + axis, e.currentTarget.valueAsNumber)}
						/></label
					>
					<span
						><small>{ends[i][0]}</small>
						<button
							type="button"
							disabled={busy || !values[i]}
							aria-label={ja ? labels[i] + "を戻す" : "Reset " + labels[i]}
							on:click={() => onUpdateSettingValue("arm_pose." + axis, 0)}>{ja ? "戻す" : "Reset"}</button
						>
						<small>{ends[i][1]}</small></span
					>
				</div>
			{/each}
		</div>
		<p>
			{ja
				? "位置は腕の長さに対する割合、角度は基本姿勢からの差です。両姿勢で共通です。入力機器の操作には連動しません。"
				: "Position offsets use arm length, angles use degrees and apply to both presets. Device activity is not captured."}
		</p>
	{/if}
</div>

<style>
	.pose {
		padding: 14px;
		border: 1px solid #8294b355;
		border-radius: 12px;
		margin-block: 10px;
	}
	.mode,
	span {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		flex-wrap: wrap;
	}
	select {
		max-width: 100%;
		min-height: 34px;
	}
	.axes {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(min(100%, 155px), 1fr));
		gap: 20px;
		margin-top: 16px;
	}
	input {
		width: 100%;
		margin: 4px 0;
		min-height: 24px;
	}
	b {
		font-variant-numeric: tabular-nums;
	}
	button {
		font-size: 0.82em;
		padding: 3px 9px;
	}
	p {
		font-size: 0.88em;
		line-height: 1.6;
		opacity: 0.85;
		margin: 8px 0 0;
	}
</style>
