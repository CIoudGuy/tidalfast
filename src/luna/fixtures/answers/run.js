// Runs `cases` against `answers` and gives those that differ, each as
// [name, wanted, got]. On a busy computer something may be late, so what
// differs runs again alone, with longer waits.
const differing = async (cases, answers, context) => {
	// The same in whatever order an object has its keys.
	const sorted = (_, v) =>
		v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort()) : v;
	const said = (v) => JSON.stringify(v, sorted);
	const answer = async (name) => {
		let late;
		const never = new Promise((_, reject) => {
			late = setTimeout(reject, 4000 * pace, new Error("timeout"));
		});
		try {
			const r = await Promise.race([Promise.resolve().then(() => cases[name](context)), never]);
			return JSON.parse(JSON.stringify(r ?? String(r)));
		} catch (e) {
			return `!${e?.name ?? typeof e}: ${e?.message ?? e}`;
		} finally {
			clearTimeout(late);
		}
	};
	const got = {};
	const right = (name) => said(got[name]) === said(answers[name]);
	let left = Object.keys({ ...answers, ...cases });
	for (pace of [1, 8, 30]) {
		const queue = [...left];
		const work = async () => {
			while (queue.length) {
				const name = queue.shift();
				got[name] = await answer(name);
			}
		};
		await Promise.all(Array.from({ length: pace === 1 ? 20 : 1 }, work));
		left = left.filter((name) => !right(name));
	}
	return left.map((name) => [name, answers[name] ?? null, got[name]]);
};
