<script lang="ts">
	import { preserveThemeEdit } from "../vendor/unuit/theme-choice";
	import { _ } from "svelte-i18n";
	import { Moon, Sun } from "lucide-svelte";
	import type { ThemeMode } from "./appSettings";

	export let mode: string;
	export let className = "segmented-control";
	export let title: string | undefined = undefined;
	export let onChange: (mode: ThemeMode) => void;
</script>

<div class={className} {title} aria-label={$_("settings.theme.label")}>
	<button class:active={mode !== "light" && mode !== "dark"} aria-pressed={mode !== "light" && mode !== "dark"} onmousedown={preserveThemeEdit} onclick={() => onChange("system")}>{$_("theme.system")}</button>
	<button class:active={mode === "light"} aria-pressed={mode === "light"} onmousedown={preserveThemeEdit} onclick={() => onChange("light")}><Sun size={15} />{$_("theme.light")}</button>
	<button class:active={mode === "dark"} aria-pressed={mode === "dark"} onmousedown={preserveThemeEdit} onclick={() => onChange("dark")}><Moon size={15} />{$_("theme.dark")}</button>
</div>
