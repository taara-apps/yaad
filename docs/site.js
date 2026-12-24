"use strict";
{
  const $ = (s, from = document) => from.querySelector(s);
  const all = (s, from = document) => [...from.querySelectorAll(s)];

  // One of several buttons is on.
  const choose = (group, then) => {
    const buttons = all("button", group);
    for (const b of buttons) b.addEventListener("click", () => {
      for (const o of buttons) o.setAttribute("aria-pressed", String(o === b));
      then(b.dataset);
    });
  };

  for (const g of all("[data-for]")) {
    const img = document.getElementById(g.dataset.for);
    choose(g, (d) => { img.src = `images/${d.img}.webp`; img.alt = d.alt; });
  }

  // The answers are the ones the app gave for these photos.
  const answers = {
    "moon": [[["Thing", "Moon"]], ["buzz-aldrin", "bootprint", "flag-1", "flag-2", "earthrise"]],
    "freedom": [[["Word", "freedom"]], ["march-on-washington"]],
    "birds in spring": [[["Thing", "Bird"], ["Time", "Spring"]], ["anhinga", "heron"]],
    "portriat": [[["Thing", "Portrait"]], ["katherine-johnson", "albert-einstein", "ella-watson", "pie-town", "at-work-on-a-bomber", "sextant", "migrant-mother", "emir-of-bukhara", "frederick-douglass", "harriet-tubman", "abraham-lincoln", "self-portrait"]],
    "1942": [[["Time", "1942"]], ["roundhouse", "sextant", "ella-watson", "shepherd", "winter-shelves"]],
    "paris": [[["Thing", "Paris"]], ["under-the-tower", "notre-dame", "eiffel-tower"]],
  };
  const shape = {"buzz-aldrin": 1.0, "bootprint": 1.0, "flag-1": 1.01, "flag-2": 0.97, "earthrise": 1.0, "march-on-washington": 1.57, "anhinga": 0.98, "heron": 1.78, "katherine-johnson": 1.24, "albert-einstein": 0.81, "ella-watson": 0.73, "pie-town": 1.31, "at-work-on-a-bomber": 1.29, "sextant": 0.76, "migrant-mother": 0.77, "emir-of-bukhara": 1.09, "frederick-douglass": 0.68, "harriet-tubman": 0.62, "abraham-lincoln": 0.86, "self-portrait": 0.8, "roundhouse": 1.3, "shepherd": 0.74, "winter-shelves": 0.74, "under-the-tower": 1.37, "notre-dame": 1.37, "eiffel-tower": 0.72};
  choose($("#asks"), ({ ask }) => {
    const [chips, photos] = answers[ask];
    $("#asked").textContent = ask;
    $("#mended").hidden = ask !== "portriat";
    const row = $("#chips");
    while (row.children.length) row.lastElementChild.remove();
    for (const [kind, value] of chips) {
      const s = document.createElement("span"), b = document.createElement("b");
      b.textContent = value;
      s.append(`${kind} `, b);
      row.append(" ", s);
    }
    $("#hits").replaceChildren(...photos.map((p) => {
      const i = new Image();
      i.src = `images/photos/${p}.webp`;
      i.alt = p.replaceAll("-", " ");
      i.style.setProperty("--a", shape[p]);
      return i;
    }));
  });

  const stack = $("#stack");
  stack.addEventListener("click", () => {
    const on = stack.getAttribute("aria-checked") !== "true";
    stack.setAttribute("aria-checked", String(on));
    $("#kittens").classList.toggle("on", on);
    $("#many").textContent = on ? "1 stack" : "3 photos";
  });

  const need = {
    ubuntu: "sudo apt install build-essential cmake nasm pkg-config \\\n  libgtk-4-dev libadwaita-1-dev \\\n  libgstreamer-plugins-base1.0-dev \\\n  libgtk-4-media-gstreamer gstreamer1.0-libav",
    fedora: "sudo dnf install gcc cmake nasm gtk4-devel \\\n  libadwaita-devel gstreamer1-plugins-base-devel",
  };
  choose($("#systems"), ({ os }) => { $("#need").textContent = need[os]; });
  const copy = $("#copy");
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($("#commands").textContent);
      copy.textContent = "Copied";
    } catch {
      getSelection().selectAllChildren($("#commands"));
      copy.textContent = "Press Ctrl+C";
    }
    setTimeout(() => { copy.textContent = "Copy"; }, 2000);
  });
}
