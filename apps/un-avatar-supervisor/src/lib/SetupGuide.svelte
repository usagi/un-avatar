<script lang="ts">
	import { avatarFeatures, type AvatarFeature } from "./avatarFeatureCatalog";

	let { target, language, onOpen }: { target: string; language: string; onOpen: (feature: AvatarFeature, receiver: boolean) => void } = $props();
	const t = (ja: string, en: string) => language.startsWith("ja") ? ja : en;
	let dialog: HTMLDialogElement;
	let selected = $state(0);
	const goals = $derived([
		{ title: t("アバターを表示する", "Show an avatar"), steps: [
			{ id: "avatar", label: t("モデルを選ぶ", "Choose a model"), note: t("VRMはそのまま選択。VRChat用はUnityのエクスポーターで Tools → U.N. Avatar → Export .unavatar から書き出します。", "Select a VRM directly. For VRChat, use Tools → U.N. Avatar → Export .unavatar in Unity.") },
			{ id: "instances", label: t("起動して確認", "Launch and check"), note: t("起動対象を確認して「起動」。プレビューにモデルが映れば完了です。", "Check the launch target, then launch and look for the model in the preview.") },
		] },
		{ title: t("カメラ・スマホで動かす", "Track with a camera or phone"), steps: [
			{ id: "receiver", label: t("UN Motionから受け取る", "Receive from UN Motion"), note: t("先にUN MotionでカメラかiFacialMocapを起動。UNMF/Z Subscriberをオンにし、送信側と受信IDを合わせます。", "Start camera or iFacialMocap capture in UN Motion. Enable UNMF/Z Subscriber and match the receiver ID.") },
			{ id: "instances", label: t("顔の動きを確認", "Check tracking"), note: t("対象のアバターを起動し、顔を左右に向けて映像が追従するか確認します。", "Launch the avatar and turn your head to check the rendered motion.") },
		] },
		{ title: t("マイクで口を動かす", "Speak into a mic"), steps: [
			{ id: "motion", label: t("UNAだけで口パク", "Use the built-in mic input"), note: t("「UNA のマイクでリップシンク」をオンにします。UN Motionから口形を送る場合、この設定は不要です。", "Enable microphone lip sync in UNA. Skip this switch if UN Motion already sends mouth shapes.") },
			{ id: "instances", label: t("話して確認", "Check speech"), note: t("対象のアバターを起動し、話すと口が動き、黙ると閉じるか確認します。", "Launch the avatar and check that the mouth moves as you speak and closes in silence.") },
		] },
		{ title: t("OBSに映す", "Show in OBS"), steps: [
			{ id: "output", label: t("Spout2の送信名を確認", "Check the Spout2 sender"), note: t("Spout2を含む出力モードを選び、OBSで使う送信名を確認します。", "Select a Spout2 output mode. Note the sender name for OBS.") },
			{ id: "instances", label: t("映像を確認", "Check the video"), note: t("アバターを起動し、OBSのSpout2ソースで同じ送信名を選んで映像を確認します。", "Launch the avatar and select the matching Spout2 source in OBS.") },
		] },
	]);
	function open(id: string) {
		const feature = avatarFeatures.find(item => item.id === (id === "receiver" ? "motion" : id));
		if (!feature) throw new Error("Unknown setup destination " + id);
		dialog.close();
		onOpen(feature, id === "receiver");
	}
</script>

<button type="button" class="setup-launch" aria-haspopup="dialog" onclick={() => dialog.showModal()}>
	{t("目的別ガイド", "Setup guide")}
</button>
<dialog bind:this={dialog} aria-labelledby="setup-title">
	<div class="guide">
		<div class="heading">
			<h2 id="setup-title">{t("何をしたいですか？", "What would you like to do?")}</h2>
			<button type="button" onclick={() => dialog.close()}>{t("閉じる", "Close")}</button>
		</div>
		<p>{t("操作対象", "Target")} · {target || t("まず「プロファイルと稼働」で新規作成してください。", "Create a profile first.")}</p>
		<div class="choices">
			{#each goals as goal, index}
				<button type="button" aria-pressed={selected === index} onclick={() => selected = index}>{goal.title}</button>
			{/each}
		</div>
		<ol aria-live="polite">
			{#each goals[selected].steps as step, index}
				<li>
					<span>{index + 1}</span>
					<div><strong>{step.label}</strong><p>{step.note}</p></div>
					<button type="button" aria-label={step.label + t(" の画面を開く", " · Open")} onclick={() => open(step.id)}>{t("開く", "Open")} →</button>
				</li>
			{/each}
		</ol>
		<p>{t("「開く」で該当画面に移動します。次の手順は「目的別ガイド」から。", "Open a step to visit its screen. Return via Setup guide for the next step.")}</p>
	</div>
</dialog>

<style>
	.setup-launch { white-space: nowrap; border: 1px solid var(--accent, #d183af); border-radius: 6px; padding: .35rem .7rem; font-size: .85rem; }
	dialog { margin: auto; padding: 0; width: min(650px, 94vw); max-height: 90vh; overflow: auto; border: 1px solid var(--border, #8888); border-radius: 16px; background: var(--panel, Canvas); color: var(--text, CanvasText); box-shadow: 0 16px 70px #080d203d; }
	dialog::backdrop { background: #10132c66; }
	.guide { padding: clamp(14px, 3vw, 26px); text-align: left; white-space: normal; font-size: 14px; line-height: 1.5; overflow-wrap: anywhere; }
	.heading, li { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
	h2 { margin: 0; font-size: 21px; font-weight: 700; }
	p { margin: 4px 0 0; opacity: .82; }
	.choices { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(220px,100%),1fr)); gap: 8px; margin: 18px 0; }
	.guide button { padding: 7px 12px; border-radius: 8px; border: 1px solid var(--border, #8888); font-size: 14px; white-space: normal; cursor: pointer; color: inherit; }
	.guide button:hover, .guide [aria-pressed=true] { background: var(--accent-soft, #d183af35); border-color: var(--accent, #d183af); }
	.guide [aria-pressed=true] { font-weight: bold; box-shadow: inset 4px 0 var(--accent, #d183af); }
	ol { margin: 0 0 14px; padding: 0; }
	li { border-bottom: 1px solid var(--border, #8888); padding: 12px 0; }
	li div { flex: 1; }
	li span { width: 26px; line-height: 26px; text-align: center; border-radius: 50%; background: var(--accent-soft, #d183af35); font-weight: bold; }
</style>
