// A page of boxes, one a shadow host with a slot, that says each event the
// pointer fires crossing from one to another: `type`, the listener's element,
// `target`, `relatedTarget` and `eventPhase`.
const crossing = (say) => {
	const name = (n) => (n === document ? "document" : n instanceof ShadowRoot ? "root" : (n?.id ?? "none"));
	const listen = (n) => {
		for (const kind of ["pointer", "mouse"])
			for (const what of ["over", "enter", "out", "leave"])
				n.addEventListener(kind + what, function (e) {
					say([e.type, name(this), name(e.target), name(e.relatedTarget), e.eventPhase].join(" "));
				});
		return n;
	};
	const box = (id, ...inside) => {
		const n = listen(document.createElement("div"));
		n.id = id;
		n.append(...inside);
		return n;
	};
	const lit = box("lit");
	lit.slot = "s";
	const [a, b, h] = [box("a", box("a1")), box("b"), box("h", lit)];
	const slot = listen(document.createElement("slot"));
	slot.id = "slot";
	slot.name = "s";
	listen(h.attachShadow({ mode: "open" })).append(box("p", box("q")), slot);
	listen(document);
	document.body.append(box("outer", a, b, h));
	return {
		// Another element in the place of the one under the pointer.
		renew: () => a.replaceChildren(box("a1")),
		drop: () => a.replaceChildren(),
		cut: () => b.remove(),
	};
};
