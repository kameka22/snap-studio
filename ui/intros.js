"use strict";
/* Feature introductions: what a version brings that needs a word and a
   choice (Snappy, the anonymous count, the next ones). One entry each in
   INTROS, in the order shown; nothing else to add for a new one but its
   entry and its texts.

   - A new user meets them in the welcome assistant (welcome.js), as its
     steps after the AI: every one available, applied when it closes.
   - A user who had the app before meets those not seen yet in the
     first-launch notice, below, at the first launch of a version that
     brings them; nothing follows the welcome assistant.

   An entry:
   - id;
   - available(): whether it has a place now (a build without an Aptabase
     key has no count to ask about);
   - seen(): whether it was answered already;
   - build(host, { notice }): the step's content, in the welcome
     assistant's look (w-badge, w-features, w-switch); built again on a
     language change, keeping the choice made; its title's id is
     `${host.id}-title`;
   - enter(host): the choice as things are now, when first shown;
   - apply(host): the choice applied, the entry marked seen;
   - summary(host): optional, the welcome summary's row, [ok, title, sub]
     (ok: true, false, or null for "later");
   - welcome: false, for a change only those who had the app before need
     to hear about (the welcome assistant already sets it up): left out of
     the assistant, and `done()` marks it seen when the assistant closes.

   `SNAP_PREVIEW_NOTICES=1` (debug builds, lib.rs notices_preview) shows
   the notice at every start with every entry, applying nothing. */

const INTROS = [
  {
    // The AI through OpenCode (0.22): what changed, and the setup kept as
    // it was unless the user goes to Settings to change it.
    id: "ai",
    welcome: false,
    available: () => true,
    seen: () => aiIntroduced(),
    build: (host) => aiIntroBuild(host, { titleId: host.id + "-title" }),
    enter: () => {},
    apply: () => aiIntroDone(),
    done: () => aiIntroDone(),
  },
  {
    id: "snappy",
    available: () => true,
    seen: () => snappyIntroduced(),
    build: (host, { notice }) => snappyIntroBuild(host, { kicker: notice, titleId: host.id + "-title" }),
    enter: (host) => {
      // Snappy needs the AI: without it, its switch is locked off and says
      // why; its own setting stays for when the AI comes back.
      const noAi = typeof aiChoice === "function" && aiChoice() === "off";
      snappyIntroSet(host, SNAP.enabled && !noAi, noAi);
    },
    apply: (host) => {
      const sw = host.querySelector("[data-snappy-on]");
      if (!sw.disabled && sw.checked !== SNAP.enabled) snappySetEnabled(sw.checked);
      snappyIntroDone();
    },
    summary: (host) => {
      const on = host.querySelector("[data-snappy-on]").checked;
      return [on ? true : null, "Snappy", tr(on ? "snappy.intro.sum_on" : "welcome.sum.ai.later")];
    },
  },
  {
    id: "analytics",
    available: () => anAvailable(),
    seen: () => !!AN.status?.noticed,
    build: (host) => anCountBuild(host, { titleId: host.id + "-title" }),
    enter: (host) => (host.querySelector("[data-an-on]").checked = AN.status?.enabled !== false),
    apply: (host) => anAnswer(anCountOn(host)),
  },
  {
    // Snapmaker's Innovation Fund (phase 2): once, to those who had the app
    // before, until its community vote closes.
    id: "community",
    welcome: false,
    available: () => communityRunning(),
    seen: () => localStorage.getItem(COMMUNITY_SEEN) === "1",
    build: (host) => communityStep(host),
    enter: () => {},
    apply: () => localStorage.setItem(COMMUNITY_SEEN, "1"),
  },
];

/* An entry's step, empty until built. */
function introSection(entry, prefix) {
  const s = document.createElement("section");
  s.className = "w-step";
  s.id = `${prefix}-${entry.id}`;
  s.dataset.intro = entry.id;
  return s;
}

/* Shown for the first time: built, and its choice as things are now. */
function introShow(entry, host, { notice = false } = {}) {
  entry.build(host, { notice });
  if (!host.dataset.entered) {
    host.dataset.entered = "1";
    entry.enter(host);
  }
}

/* ------------------------------------------------------------ the notice */

/* The first-launch notice: the welcome assistant's track, dots and
   buttons, with the entries not seen yet. */
const NT = { open: false, list: [], at: 0, preview: false, close: null };

function ntShow() {
  const steps = [...$("nt-track").children];
  steps.forEach((el, i) => {
    el.classList.toggle("on", i === NT.at);
    el.inert = i !== NT.at;
  });
  $("nt-track").style.transform = `translateX(${-100 * NT.at}%)`;
  $("nt-dots").innerHTML = NT.list.length > 1 ? NT.list.map((_, i) => `<i class="${i === NT.at ? "on" : ""}"></i>`).join("") : "";
  $("nt-back").classList.toggle("invisible", NT.at === 0);
  $("nt-ok").textContent = tr(NT.at < NT.list.length - 1 ? "common.continue" : "an.ok");
  document.querySelector("#ntmodal .nt-card").setAttribute("aria-labelledby", `${steps[NT.at].id}-title`);
}

/* Opens the notice with the entries not seen yet; none, nothing opens. */
async function launchNotices() {
  if (NT.open) return;
  await (AN.status || anStatus());
  // The AI's provider as decided for this install, before it is shown.
  if (typeof AIS !== "undefined") await AIS.init.catch(() => {});
  NT.preview = await invoke("notices_preview").catch(() => false);
  NT.list = introsFor("notice", INTROS, { preview: NT.preview });
  if (!NT.list.length) return;
  NT.open = true;
  NT.at = 0;
  const track = $("nt-track");
  track.innerHTML = "";
  for (const entry of NT.list) {
    const host = introSection(entry, "nt");
    track.appendChild(host);
    introShow(entry, host, { notice: true });
  }
  const modal = $("ntmodal");
  ntShow();
  openSheet(modal);
  requestAnimationFrame(() => $("nt-ok").focus());
  const done = () => {
    if (!NT.open) return;
    NT.open = false;
    NT.close = null;
    modal.onkeydown = $("nt-ok").onclick = $("nt-back").onclick = null;
    closeSheet(modal);
    if (NT.preview) return;
    // Only the steps reached: the others come back at the next launch.
    NT.list.slice(0, NT.at + 1).forEach((entry, i) => entry.apply(track.children[i]));
  };
  // Closed from a step (the AI's "Change in Settings"): as by its button.
  NT.close = done;
  $("nt-ok").onclick = () => {
    if (NT.at < NT.list.length - 1) {
      NT.at++;
      ntShow();
    } else done();
  };
  $("nt-back").onclick = () => {
    NT.at = Math.max(0, NT.at - 1);
    ntShow();
  };
  // Escape or closing: the choices as they are.
  modal.onkeydown = (e) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    done();
  };
}

window.addEventListener("langchange", () => {
  if (!NT.open) return;
  NT.list.forEach((entry, i) => entry.build($("nt-track").children[i], { notice: true }));
  ntShow();
});

/* ------------------------------------------------------------ the AI */

/* The AI through OpenCode, introduced once to those who had the app
   before; a new user sets it up in the welcome assistant. */
const AI_INTRO_KEY = "snapstudio.ai.opencode.intro";
const aiIntroduced = () => !!localStorage.getItem(AI_INTRO_KEY);
const aiIntroDone = () => localStorage.setItem(AI_INTRO_KEY, "1");

const AI_INTRO_ICONS = {
  badge: '<svg viewBox="0 0 24 24"><path d="M19 9l1.25-2.75L23 5l-2.75-1.25L19 1l-1.25 2.75L15 5l2.75 1.25zm-7.5.5L9 4 6.5 9.5 1 12l5.5 2.5L9 20l2.5-5.5L17 12zM19 15l-1.25 2.75L15 19l2.75 1.25L19 23l1.25-2.75L23 19l-2.75-1.25z"/></svg>',
  free: '<svg viewBox="0 0 24 24"><path d="M20 6h-2.2A3 3 0 0 0 12 3.8 3 3 0 0 0 6.2 6H4a2 2 0 0 0-2 2v3h20V8a2 2 0 0 0-2-2M9 6a1 1 0 1 1 1-1v1zm6 0h-1V5a1 1 0 1 1 1 1M3 13v7a2 2 0 0 0 2 2h6v-9zm10 9h6a2 2 0 0 0 2-2v-7h-8z"/></svg>',
  providers: '<svg viewBox="0 0 24 24"><path d="M16 7V3h-2v4h-4V3H8v4a2 2 0 0 0-2 2v5.5L9.5 18v3h5v-3l3.5-3.5V9a2 2 0 0 0-2-2"/></svg>',
  claude: '<svg viewBox="0 0 24 24"><path d="M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z"/></svg>',
  keep: '<svg viewBox="0 0 24 24"><path d="M13 3a9 9 0 0 0-9 9H1l3.9 3.9L9 12H6a7 7 0 1 1 2.1 5l-1.4 1.4A9 9 0 1 0 13 3m-1 5v5l4.3 2.5.7-1.2-3.5-2.1V8z"/></svg>',
};

/* What changed, the setup in use, and the way to Settings to change it.
   Built again on a language change. */
function aiIntroBuild(host, { titleId = "" } = {}) {
  host.innerHTML = `
    <div class="w-badge">${AI_INTRO_ICONS.badge}</div>
    <span class="snappy-kicker">${esc(tr("ai.intro.kicker"))}</span>
    <h1${titleId ? ` id="${titleId}"` : ""}>${esc(tr("ai.intro.title"))}</h1>
    <p class="w-lead">${esc(tr("ai.intro.lead"))}</p>
    <ul class="w-features">${["free", "providers", "claude", "keep"].map((k) => `<li>${AI_INTRO_ICONS[k]}<span>${esc(tr("ai.intro." + k))}</span></li>`).join("")}</ul>
    <div class="grow-row w-switch">
      <span class="k">${esc(tr("ai.intro.current"))}<small data-ai-intro-current>${esc(aiProviderLabel())}</small></span>
      <button type="button" class="btn" data-ai-intro-change>${esc(tr("ai.intro.change"))}</button>
    </div>`;
  host.querySelector("[data-ai-intro-change]").addEventListener("click", () => {
    if (NT.close) NT.close();
    aiOpenSettings();
  });
}

/* The setup shown follows a change made meanwhile. */
window.addEventListener("aichange", () => {
  document.querySelectorAll("[data-ai-intro-current]").forEach((el) => (el.textContent = aiProviderLabel()));
});

/* ------------------------------------------------------------ support */

/* Supporting Snap Studio: a star on GitHub, a word on its Innovation Fund
   topic, the fund's community vote. Its step in the notice, its card in
   Settings → About; the fund's part only while the fund runs. */
const COMMUNITY = {
  star: "https://github.com/kameka22/snap-studio",
  forum: "https://forum.snapmaker.com/t/snap-studio-the-desktop-workshop-for-the-snapmaker-u1-from-file-to-print/43847",
  // The fund's community vote (snapmaker.com/innovation-fund), UTC.
  vote: [Date.UTC(2026, 11, 25), Date.UTC(2027, 0, 3, 23, 59)],
};
const COMMUNITY_SEEN = "snapstudio.communitySupportSeen";
const COMMUNITY_DONE = "snapstudio.communitySupportDone";
const communityRunning = (now = Date.now()) => now <= COMMUNITY.vote[1];

const COMMUNITY_ICONS = {
  // A light bulb, its rays apart (they shine in turn).
  bulb: '<svg viewBox="0 0 64 64" aria-hidden="true"><g class="cm-rays"><path d="M32 4v7M12.2 12.2l5 5M51.8 12.2l-5 5M4 32h7M53 32h7"/></g><path class="cm-glass" d="M32 15a15 15 0 0 0-9 27c1.6 1.2 2.5 3 2.5 5v2h13v-2c0-2 .9-3.8 2.5-5a15 15 0 0 0-9-27z"/><path class="cm-base" d="M25.5 52h13v3.5a2.5 2.5 0 0 1-2.5 2.5h-8a2.5 2.5 0 0 1-2.5-2.5z"/><path class="cm-fil" d="M28 44v-8l4-4 4 4v8"/></svg>',
  star: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2.5l2.9 6 6.6.9-4.8 4.6 1.2 6.5L12 17.4l-5.9 3.1 1.2-6.5L2.5 9.4l6.6-.9z"/></svg>',
  forum: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 3h16a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H9l-5 4v-4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2m3 5v2h10V8zm0 4v2h7v-2z"/></svg>',
  check: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z"/></svg>',
  vote: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M18 13h-.7l-2 2h1.9l1.8 2H5l1.8-2h2l-2-2H6l-3 3v4a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-4zm-1-5-5 5-3.5-3.5 5-5zm-4.3-6.7L6.3 7.6a1 1 0 0 0 0 1.4l4.9 4.9a1 1 0 0 0 1.4 0l6.4-6.4a1 1 0 0 0 0-1.4L14.1 1.3a1 1 0 0 0-1.4 0"/></svg>',
};

const communityDone = () => {
  try {
    return JSON.parse(localStorage.getItem(COMMUNITY_DONE) || "{}") || {};
  } catch {
    return {};
  }
};

/* The fund's emblem: Snap Studio's own drawing, not Snapmaker's artwork. */
function communityEmblem() {
  return `<div class="cm-emblem" aria-hidden="true">
      <span class="cm-ring"></span>
      <span class="cm-disc">${COMMUNITY_ICONS.bulb}</span>
      <i class="cm-spark s1"></i><i class="cm-spark s2"></i><i class="cm-spark s3"></i><i class="cm-spark s4"></i>
    </div>`;
}

/* The two things to do, as cards: done ones say thanks. */
function communityCards() {
  const done = communityDone();
  const text = { star: [tr("community.star"), tr("community.star_sub")], forum: [tr("community.forum"), tr("community.forum_sub")] };
  return ["star", "forum"]
    .map(
      (k) => `<button type="button" class="cm-card cm-${k}${done[k] ? " done" : ""}" data-community="${k}">
        <span class="cm-ic">${COMMUNITY_ICONS[k]}<span class="cm-ok">${COMMUNITY_ICONS.check}</span></span>
        <span class="cm-txt"><b>${esc(text[k][0])}</b><small data-sub>${esc(done[k] ? tr("community.thanks") : text[k][1])}</small></span>
        <span class="cm-go" aria-hidden="true">↗</span>
      </button>`
    )
    .join("");
}

/* The vote's dates, as this language says them. */
function communityVote() {
  const f = new Intl.DateTimeFormat(document.documentElement.lang || undefined, { day: "numeric", month: "long", timeZone: "UTC" });
  return `<p class="cm-vote">${COMMUNITY_ICONS.vote}<span>${esc(tr("community.vote", { from: f.format(COMMUNITY.vote[0]), to: f.format(COMMUNITY.vote[1]) }))}</span></p>`;
}

/* The notice's step. */
function communityStep(host) {
  host.classList.add("cm-step");
  host.innerHTML = `
    ${communityEmblem()}
    <span class="snappy-kicker cm-kicker">${esc(tr("community.kicker"))}</span>
    <h1 id="${host.id}-title">${esc(tr("community.title"))}</h1>
    <p class="w-lead">${esc(tr("community.lead"))}</p>
    <div class="cm-cards">${communityCards()}</div>
    ${communityVote()}
    <p class="w-note">${esc(tr("community.later"))}</p>`;
}

/* Settings → About: the fund's card while it runs, then the two links. */
function communityAbout() {
  const host = $("about-community");
  if (!host) return;
  const running = communityRunning();
  host.className = running ? "cm-about" : "cm-about cm-after";
  host.innerHTML = running
    ? `<div class="cm-about-head">${communityEmblem()}<span><b>${esc(tr("community.title"))}</b><small>${esc(tr("community.lead"))}</small></span></div>
       <div class="cm-cards">${communityCards()}</div>
       ${communityVote()}`
    : `<div class="cm-cards">${communityCards()}</div>`;
}

/* A little burst of confetti from `el`. */
function communityBurst(el) {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const colours = ["#FFD60A", "#FF9F0A", "#FF375F", "#30D158", "#0A84FF", "#BF5AF2"];
  const box = document.createElement("span");
  box.className = "cm-burst";
  for (let i = 0; i < 18; i++) {
    const p = document.createElement("i");
    const a = (Math.PI * 2 * i) / 18 + Math.random() * 0.4;
    const d = 40 + Math.random() * 50;
    p.style.cssText = `--x:${Math.cos(a) * d}px;--y:${Math.sin(a) * d - 20}px;--r:${Math.random() * 540 - 270}deg;background:${colours[i % colours.length]}`;
    box.appendChild(p);
  }
  el.appendChild(box);
  setTimeout(() => box.remove(), 1000);
}

/* A card clicked: its page opens, the card says thanks (every copy of it). */
document.addEventListener("click", (e) => {
  const card = e.target.closest("[data-community]");
  if (!card) return;
  const k = card.dataset.community;
  invoke("plugin:opener|open_url", { url: COMMUNITY[k] }).catch((err) => toast(String(err), true));
  const done = communityDone();
  done[k] = true;
  localStorage.setItem(COMMUNITY_DONE, JSON.stringify(done));
  communityBurst(card);
  document.querySelectorAll(`[data-community="${k}"]`).forEach((c) => {
    c.classList.add("done");
    c.querySelector("[data-sub]").textContent = tr("community.thanks");
  });
});

communityAbout();
window.addEventListener("langchange", communityAbout);
