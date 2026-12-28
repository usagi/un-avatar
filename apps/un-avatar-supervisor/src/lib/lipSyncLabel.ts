export function lipSyncLabel(status: string, ja: boolean): string {
	return status === "tracked_jaw" ? (ja ? "顔の顎入力を優先中" : "Face tracking has jaw priority")
		: status === "auto_viseme" ? (ja ? "自動口形を優先中" : "Auto visemes have priority")
		: status === "unm_microphone" ? (ja ? "UNMotion のマイクを優先中" : "UNMotion microphone has priority")
		: status;
}
