"use strict";
/* Model libraries the user adds to Explore (library.js): their address as
   typed, their name, a site already there, and what is kept of them.
   Pure, for scripts/test-library.js. */

/* An address as typed, made a page's: "https://" added when it has no
   scheme ("printables.com"); http(s) only, with a host, never a user
   name or password in it. Null when it is not one. */
function libUrl(value) {
  let text = String(value ?? "").trim();
  if (!text) return null;
  if (!/^[a-z][a-z0-9+.-]*:/i.test(text)) text = "https://" + text.replace(/^\/+/, "");
  try {
    const url = new URL(text);
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return null;
    // A host of letters only ("https://foo") is a typo, but for localhost.
    if (!url.hostname || (!url.hostname.includes(".") && !url.hostname.includes(":") && url.hostname !== "localhost")) return null;
    return url.href;
  } catch {
    return null;
  }
}

/* The host an address is known by: lower case, without "www.". */
function libHost(url) {
  try {
    return new URL(url).hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return "";
  }
}

/* A library's name: the one given, else its host ("printables.com"). */
const libName = (name, url) => String(name ?? "").trim() || libHost(url);

/* Two addresses of one page: same host (with or without "www."), same
   path (with or without its last "/"); the scheme, query and anchor do
   not count. */
function libSamePage(a, b) {
  const key = (u) => {
    try {
      const url = new URL(u);
      return libHost(u) + url.pathname.replace(/\/+$/, "");
    } catch {
      return null;
    }
  };
  const ka = key(a);
  return ka !== null && ka === key(b);
}

/* The site already there at `url`, built-in or added (`except` aside: the
   one being renamed). */
const libFindSite = (url, sites, except = null) => sites.find((s) => s.id !== except && libSamePage(s.url, url)) || null;

/* The libraries kept (localStorage's text): those still valid, as sites. */
function libReadCustom(raw) {
  let stored;
  try {
    stored = JSON.parse(raw || "[]");
  } catch {
    return [];
  }
  if (!Array.isArray(stored)) return [];
  return stored
    .filter((s) => s && typeof s.id === "string" && /^custom-[a-z0-9-]+$/.test(s.id) && typeof s.name === "string" && s.name.trim() && typeof s.url === "string" && libUrl(s.url))
    .map(({ id, name, url, description }) => ({
      id,
      name: name.trim(),
      url: libUrl(url),
      // Unset until the site was read once (then "" when it has none).
      ...(typeof description === "string" ? { description: description.trim().slice(0, LIB_DESC_MAX) } : {}),
      custom: true,
      hub: "library",
    }));
}

/* What is kept of them: id, name, address and description. */
const libWriteCustom = (sites) => JSON.stringify(sites.map(({ id, name, url, description }) => ({ id, name, url, ...(description === undefined ? {} : { description }) })));

/* A description's longest: about two lines of a card. */
const LIB_DESC_MAX = 300;

if (typeof module !== "undefined") module.exports = { libUrl, libHost, libName, libSamePage, libFindSite, libReadCustom, libWriteCustom };
