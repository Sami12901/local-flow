(function () {
  // 1.5s Motion-Graphics Intro Controller (Instant Click / Tap / Key Skip)
  (function initSiteIntro() {
    var intro = document.getElementById('site-intro');
    if (!intro) return;

    var reducedMotion = false;
    try {
      reducedMotion =
        window.matchMedia &&
        window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    } catch (e) {}

    if (reducedMotion) {
      intro.hidden = true;
      return;
    }

    var closed = false;
    var hideTimer = null;
    var cleanupTimer = null;

    function finishHide(delayMs) {
      cleanupTimer = window.setTimeout(function () {
        intro.hidden = true;
      }, delayMs);
    }

    function skipNow(ev) {
      if (closed) return;
      if (ev && ev.type === 'keydown') {
        var k = ev.key;
        if (k !== 'Escape' && k !== ' ' && k !== 'Enter') return;
      }
      closed = true;
      if (hideTimer) window.clearTimeout(hideTimer);
      if (cleanupTimer) window.clearTimeout(cleanupTimer);
      intro.classList.add('is-skipped');
      document.removeEventListener('keydown', skipNow);
      finishHide(130);
    }

    intro.addEventListener('pointerdown', skipNow);
    intro.addEventListener('click', skipNow);
    document.addEventListener('keydown', skipNow);

    hideTimer = window.setTimeout(function () {
      if (closed) return;
      closed = true;
      intro.classList.add('is-leaving');
      document.removeEventListener('keydown', skipNow);
      finishHide(290);
    }, 1500);
  })();

  var REPO = 'Sami12901/local-flow';
  var RELEASES_API = 'https://api.github.com/repos/' + REPO + '/releases?per_page=12';
  var SITE_URL = 'https://sami12901.github.io/local-flow/';
  var CACHE_KEY = 'lf_releases_cache_v5';
  var CACHE_TTL_MS = 10 * 60 * 1000;

  var FALLBACK_RELEASES = [
    {
      tag_name: 'v0.4.2',
      name: 'Local Flow v0.4.2 — Wispr-Speed Performance Overhaul, Zero-Focus Flow Bar & Fast Bangla ASR',
      published_at: '2026-12-27T13:45:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.4.2',
      body:
        '### Performance Overhaul & Wispr Flow Parity\n' +
        '- **Zero 65ms IPC / Win32 Resize Storm**: Decoupled reactive meter levels onto a tiny `audio-levels` signal, throttled meeting ticks to 1 Hz, deduplicated DOM & overlay window resizes, and moved KB index rebuilds off async worker threads.\n' +
        '- **3–5x Faster Default Whisper Decoding & Pause Chunking**: Kept `Balanced` on fast greedy (`beam=1`) with temperature fallback (leaving `Accurate Bangla` `beam=5` explicit), wired `use_gpu`, and added background pause-clause chunking on >4s dictations.\n' +
        '- **Non-Activating Flow Bar (`WS_EX_NOACTIVATE`) & Instant Paste**: Clicking Flow Bar or Action Chips no longer steals active app focus; deterministic text pastes in <2ms before optional background `Medium` LLM cleanup, reduced PTT min-hold (`180ms`), and `900ms` safe clipboard restore.\n' +
        '- **Android JNI Caching & Smart Startup**: Cached `libwhisper_lf.so` context + `best_of=1` in C++ (`lf_whisper_prewarm`), warmed only ASR at startup, and lowered idle `llama-server` unload to 5 minutes.',
      assets: [
        {
          name: 'Local.Flow_0.4.2_x64-setup.exe',
          size: 10800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 33200000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.4.1',
      name: 'Local Flow v0.4.1 — Live Notetaker v2, Local MCP Server, Android Bubble/IME Polish & Docs Fixes',
      published_at: '2026-12-26T18:00:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.4.1',
      body:
        '### Updates 4–5: Live Notetaker v2, Local MCP & Android Polish\n' +
        '- **Live Notetaker v2**: Streaming ~12s meeting transcripts, inline speaker rename, structured Decisions Made / Discussion & Ideas / Next Steps summaries, Contacts/@mentions, reusable Markdown Ask Skills, multi-turn Ask Anything with cited RAG sources, and Otter / Granola / SRT / VTT transcript import.\n' +
        '- **Opt-In Local 127.0.0.1 HTTP JSON-RPC 2.0 MCP Server**: Constant-time Bearer token auth exposing strictly meetings, folders, action items & Ask Skills (never dictations, history, dictionary, Scratchpad notes, or API keys) plus GitHub release update checker.\n' +
        '- **Scratchpad Data-Loss & Markdown Fixes**: Hoisted editor signals so refreshes never lose typing, fixed textarea selection wrapping, added 2s debounced autosave, Delete Note confirm, safe Markdown Write/Split/Preview, and AI Transform Undo/Diff.\n' +
        '- **Android Bubble & Voice Keyboard IME Polish**: Auto-waking 10-min snooze, persisted edge/Y & rotation clamp, shake-to-wake debounce, START_STICKY, password-field auto-paste safety block, EN/বাংলা + Style IME pills, compact utility row, light/dark mode, AudioFocus/BT SCO, silent-mic detector, notification channel, and ACTION_SEND share-to-Notetaker.\n' +
        '- **Website & Docs Fixes**: Removed duplicate #showcase & ribbon HTML IDs, removed outdated Android Accessibility paste claim, aligned verified Bengali model sizes (175 MB / 539 MB / 610 MB ★ / 786 MB), and updated beta upgrade notice.',
      assets: [
        {
          name: 'Local.Flow_0.4.1_x64-setup.exe',
          size: 10800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 33200000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.4.0',
      name: 'Local Flow v0.4.0 — Bangla Engine v2, Audio Playback, Shortcuts v2, Transforms Studio & Your Flow',
      published_at: '2026-12-26T09:30:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.4.0',
      body:
        '### Updates 1–3: Bangla Engine v2 & Wispr-Inspired Architecture\n' +
        '- **Bangla Engine v2 & Audio Pipeline**: Unicode NFC + Nukta precomposition, windowed sinc resampler, pure-Rust AdaptiveVad, 25s overlapping chunking, warm Linux/Windows whisper-server & llama-server, and verified Apache-2.0 Bengali GGML models (Small 175 MB, Tugstugi 539 MB, Q6_K 610 MB ★, Q8_0 786 MB).\n' +
        '- **History Audio Playback & Shortcuts v2**: Date-grouped History with inline audio playback (14-day retention) & Flag/Retry, Dictionary Suggestions queue + RFC-4180 CSV import/export, Rich-text Snippets, up to 4 bindings/action with conflict validation, Gemini & Claude BYOK presets, and sensitive-field privacy guards.\n' +
        '- **Hub Shell, Style v2, Transforms Studio & Insights**: Matte dark/ivory Hub, EN + বাংলা Style previews, Transforms Studio (Opt in, Auto Apply, 5 Base Polish + custom rules, 5 writing samples, LCS Diff), 12-week Insights heatmap + WPM gauge + private SVG Share Card, and theme-aware draggable Flow Bar v2.',
      assets: [
        {
          name: 'Local.Flow_0.4.0_x64-setup.exe',
          size: 10600000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/tag/v0.4.0',
        },
        {
          name: 'local-flow-android.apk',
          size: 33000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/tag/v0.4.0',
        },
      ],
    },
    {
      tag_name: 'v0.3.0',
      name: 'Local Flow v0.3.0 — Live Translate (বাংলা ⇄ EN), বাংলা শুদ্ধি, Knowledge Base RAG, Action Chips & Calendar .ics',
      published_at: '2026-12-17T12:55:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.3.0',
      body:
        '### 5 New Major Offline Capabilities\n' +
        '- **Live Translate Dictation (বাংলা ⇄ English)**: Speak বাংলা and paste English (or EN → বাংলা) 100% offline with zero paste regression, toggleable shortcut, Flow Bar 🌐 indicator, and dual history log.\n' +
        '- **বাংলা শুদ্ধি (Bangla Proofreader)**: One-click Transform & Auto-Proofread fixing বাংলা spelling, কার & যুক্তাক্ষর while preserving Banglish technical words.\n' +
        '- **Personal Knowledge Base (Offline RAG)**: Hybrid SQLite FTS5 + Multilingual E5 Small semantic search across all dictations, notes & meetings, global Hub search bar, and cited Ask Anything (`Everything` scope).\n' +
        '- **Post-Dictation Action Chips**: Temporary refinement chips under the Flow Bar (`Make shorter`, `Make formal`, `বাংলা⇄EN Translate`, `Extract todos`) with Undo and non-interleaving generation lock.\n' +
        '- **Action Items → Calendar .ics & Reminders**: EN/বাংলা deadline parsing (`কাল সকাল ৯টা`, `Friday 3pm`), RFC 5545 `VTODO` + `VALARM` export, Upcoming 7-day card, and duplicate-safe desktop OS reminders.',
      assets: [
        {
          name: 'Local.Flow_0.3.0_x64-setup.exe',
          size: 10200000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 32500000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.9',
      name: 'Local Flow v0.2.9 — বাংলা + English AI & Voice Models, Warm-RAM Speed Boost & Live Waveforms',
      published_at: '2026-12-16T05:25:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.9',
      body:
        '### বাংলা + English Models & Lower Latency\n' +
        '- **New Bilingual Voice & AI Models**: Added Bangla Whisper Small (Q5), Bangla Whisper Medium (Tugstugi Q5), Whisper Medium Multilingual, Qwen3 1.7B Instruct, and Gemma 3 4B Instruct with one-click Use AI Model activation.\n' +
        '- **Persistent Warm Servers**: Auto-bootstrapped `whisper-server` & `llama-server` stay warm in RAM over clean UTF-8 HTTP, eliminating CLI banners/mojibake and cutting voice & summary latency.\n' +
        '- **Live Voice Equalizer Fix**: Upgraded microphone RMS compression + smoothing, kept Flow Bar & Hub EQ spans reactive in-place, and exempted live voice telemetry from reduced-motion freezes.\n' +
        '- **Bilingual Video & Meeting Notetaker**: Added explicit Audio Language & Summary Output Language (`Auto / বাংলা / English`) selectors for recordings and imported videos.',
      assets: [
        {
          name: 'Local.Flow_0.2.9_x64-setup.exe',
          size: 9800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 32000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.6',
      name: 'Local Flow v0.2.6 — Desktop Single-Instance, Reliable Ctrl+Win Shortcuts & Android In-Place Flow Bubble',
      published_at: '2026-12-15T15:20:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.6',
      body:
        '### Desktop Reliability & Flow Bar Fixes\n' +
        '- **Single-Instance & Close-to-Tray**: Launching Local Flow again now focuses the existing window instead of opening a duplicate app; closing Hub hides cleanly to the system tray, and tray left-click opens Hub.\n' +
        '- **Hold Ctrl+Win & Double-Tap Fix**: Suppressed Start Menu interception when holding Ctrl+Win, serialized shortcut events to prevent race conditions, and fixed rapid double-tap Hands-Free lock.\n' +
        '- **Flow Bar Open-Hub Button**: Hovering the Flow Bar pill or orb reveals an instant Open Hub button alongside single-click dictation.\n' +
        '### Android Voice & Responsive Phone Redesign\n' +
        '- **Android AudioRecord & In-Place Bubble**: Added native 16 kHz AudioRecord JNI streaming and an in-place Wispr-style recording pill ([✕] waveform [✓]) over any app without leaving your chat.\n' +
        '- **Adaptive Mobile Layout**: Fluid clamp() scaling across all Android phone sizes (`html.is-android` + viewport-fit=cover), clean stacked history cards, and scrollable pill tabs.',
      assets: [
        {
          name: 'Local.Flow_0.2.6_x64-setup.exe',
          size: 9800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 32000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.5',
      name: 'Local Flow v0.2.5 — Mobile-First Android Redesign, Voice Keyboard Fix & Security Hardening',
      published_at: '2026-12-15T00:10:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.5',
      body:
        '### Critical Android & Voice Fixes\n' +
        '- **Mobile-First Android Redesign**: Dedicated responsive phone header with Local Flow mark, prominent Wispr-style pulsing Tap-to-Speak Orb card, compact 3-up metrics, safe-area padding, and desktop shortcut clutter hidden on touch screens.\n' +
        '- **Android Back Button Navigation**: Wired WebView history + popstate so system Back navigates cleanly to Home and closes modals instead of exiting the app.\n' +
        '- **Voice Keyboard & Bubble Action Fix**: Rebuilt LocalFlowInputMethodService with the Local Flow logo, one-tap dictation launcher, automatic transcript insertion on return, Paste/Backspace/Switch Keyboard controls, and fixed floating bubble tap action.\n' +
        '- **Live Equalizer & Clear Error Alerts**: Added animated audio waveform bar during dictation, proactive Android mic permission prompting, and dismissible inline error banners.\n' +
        '### Security Hardening\n' +
        '- **Zero-Leak Backups & Key Protection**: Stripped BYOK API keys from ZIP backups, moved Gemini keys out of query URLs into x-goog-api-key headers, and enabled explicit Tauri & Website CSP.',
      assets: [
        {
          name: 'Local.Flow_0.2.5_x64-setup.exe',
          size: 9800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 32000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.4',
      name: 'Local Flow v0.2.4 — Android Startup Crash & Permission Popup Fix',
      published_at: '2026-12-14T15:00:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.4',
      body:
        '### Critical Android Fixes\n' +
        '- **Fixed Launch Crash**: Resolved missing libc++_static and libc++abi linkage inside arm64-v8a and armeabi-v7a native libraries so Android opens reliably.\n' +
        '- **Play Protect & Install Cleanliness**: Replaced Android Debug keystore with dedicated release certificate, removed high-risk AccessibilityService screen-reading flags, and made overlay bubble opt-in.\n' +
        '- **First-Launch Permission Popup**: Added single welcome permission popup inside the app plus working live permission toggles in Settings -> Android.',
      assets: [
        {
          name: 'Local.Flow_0.2.4_x64-setup.exe',
          size: 9800000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 32000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.3',
      name: 'Local Flow v0.2.3 — Video-to-Note & Multi-AI Hub',
      published_at: '2026-12-14T14:00:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.3',
      body:
        '### New Features\n' +
        '- **Video-to-Note & System Audio Capture**: Capture live playback sound from playing videos (WASAPI loopback + mic mixer) or import MP4/MKV/WebM/MP3/WAV files to generate timestamped transcripts and structured AI notes.\n' +
        '- **Multi-AI PC Support & Local Summarization**: Run local GGUF models (Qwen 2.5 0.5B/1.5B/3B, Llama 3.2) offline via auto-bootstrapped llama-cli, scan local Ollama models, and save/switch multiple AI profiles on PC.\n' +
        '### Bug Fixes & Website Polish\n' +
        '- **Notetaker & Offline Summarizer Fixes**: Replaced static summary caching with live reactive updates, added responsive layout, and built a real TF/cue extractive offline summarizer.\n' +
        '- **Website Layout Fixes**: Fixed download button vertical padding, mobile header overflow clipping, tablet nav wrapping, italic descender underline spacing, and release bullet formatting.',
      assets: [
        {
          name: 'Local.Flow_0.2.3_x64-setup.exe',
          size: 10500000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
        {
          name: 'local-flow-android.apk',
          size: 59000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/latest',
        },
      ],
    },
    {
      tag_name: 'v0.2.2',
      name: 'Local Flow v0.2.2 — Shortcut Customizer & Global Hotkeys',
      published_at: '2026-12-14T13:04:00Z',
      html_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.2',
      body:
        '### Critical Fixes & Improvements\n' +
        '- **Interactive Global Shortcut Customizer**: Added live key-combo capture in Settings -> General supporting Ctrl+Win, F1-F24, Alt+Space, Mouse4/5, and Reset Defaults.\n' +
        '- **Global Hotkey Reliability**: Fixed stuck modifiers via GetAsyncKeyState reconciliation, LLKHF_INJECTED filtering, and Linux X11 polling.\n' +
        '- **Complete Shortcut Action Wiring**: Wired Polish, Prompt Engineer, ViewDiff, and TriggerNotetaker actions.',
      assets: [
        {
          name: 'Local.Flow_0.2.2_x64-setup.exe',
          size: 9195000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.2',
        },
        {
          name: 'local-flow-android.apk',
          size: 59000000,
          download_count: 0,
          browser_download_url: 'https://github.com/' + REPO + '/releases/tag/v0.2.2',
        },
      ],
    },
  ];

  var cachedReleases = FALLBACK_RELEASES;
  var currentFilter = 'all';

  // Theme toggle
  var themeBtn = document.getElementById('theme-toggle');
  if (themeBtn) {
    themeBtn.addEventListener('click', function () {
      var cur = document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
      var next = cur === 'dark' ? 'light' : 'dark';
      document.documentElement.setAttribute('data-theme', next);
      localStorage.setItem('lf_web_theme', next);
    });
  }

  // Toast & Copy Share Link
  var toastTimer = null;
  function showToast(msg) {
    var el = document.getElementById('toast');
    if (!el) return;
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () {
      el.classList.remove('show');
    }, 2400);
  }

  var shareButtons = document.querySelectorAll('.share-trigger');
  shareButtons.forEach(function (btn) {
    btn.addEventListener('click', function () {
      var url = window.location.protocol.startsWith('http') ? window.location.href.split('#')[0] : SITE_URL;
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(url).then(
          function () { showToast('Website link copied! Ready to share.'); },
          function () { showToast('Share link: ' + url); }
        );
      } else {
        showToast('Share link: ' + url);
      }
    });
  });

  // Scroll Reveal animations
  var revealEls = document.querySelectorAll('[data-reveal]');
  if ('IntersectionObserver' in window) {
    var io = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            entry.target.classList.add('is-visible');
            io.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.12 }
    );
    revealEls.forEach(function (el) { io.observe(el); });
  } else {
    revealEls.forEach(function (el) { el.classList.add('is-visible'); });
  }

  // Interactive Demo Tabs
  var DEMOS = {
    dictation: {
      caption: 'Natural speech with Backtrack & Cleanup',
      engine: 'Offline Whisper',
      bar: 'Listening',
      raw: '"Umm let\'s meet Thursday at 4, actually make it Friday at 3 pm."',
      clean: 'Let\'s meet Friday at 3:00 PM.',
    },
    command: {
      caption: 'Command Mode (Ctrl+Alt+Win) — Rewrite Selected Text',
      engine: 'Local Qwen3 / BYOK',
      bar: 'Command Mode',
      raw: '"Make this polite and concise for a client email."',
      clean: 'Hi Sarah — I\'ve attached the updated timeline. Let me know if Tuesday works for a quick review.',
    },
    notetaker: {
      caption: 'Live Notetaker v2 — Streaming Transcript, Speaker Rename, Ask Skills & Otter/SRT/VTT Import',
      engine: 'Local AI + 127.0.0.1 MCP',
      bar: 'Streaming Live',
      raw: '"[01:14 · Speaker 1]: আজকে আমরা Rust symphonia দিয়ে অডিও ও বাংলা নোটস টেস্ট করছি।"',
      clean: 'Decisions Made / Discussion / Next Steps: ভিডিও ও মিটিং থেকে বাংলা + EN নোটস, @mentions ও Action Item তৈরি।',
    },
    scratchpad: {
      caption: 'Markdown Scratchpad (Write / Split / Preview), বাংলা শুদ্ধি & AI Transform Undo/Diff',
      engine: 'Local Flow v0.4.1',
      bar: 'Action Chips Ready',
      raw: '"আমী কালকে অভিস যাব এবং Rust PR টা রিভিউ করব।"',
      clean: 'আমি কালকে অফিসে যাব এবং Rust PR টা রিভিউ করব।  • Autosaved · Undo · Diff · Extract todos',
    },
  };

  var demoTabs = document.querySelectorAll('.stage-tab');
  demoTabs.forEach(function (tab) {
    tab.addEventListener('click', function () {
      var key = tab.getAttribute('data-demo');
      var data = DEMOS[key];
      if (!data) return;
      demoTabs.forEach(function (t) { t.classList.remove('active'); });
      tab.classList.add('active');
      document.getElementById('demo-caption').textContent = data.caption;
      document.getElementById('demo-engine-label').textContent = data.engine;
      document.getElementById('sim-bar-label').textContent = data.bar;
      document.getElementById('demo-raw').textContent = data.raw;
      document.getElementById('demo-clean').textContent = data.clean;
    });
  });

  function formatMb(bytes) {
    if (!bytes || bytes <= 0) return '';
    return (bytes / (1024 * 1024)).toFixed(1) + ' MB';
  }

  function formatDate(iso) {
    if (!iso) return '';
    try {
      return new Date(iso).toLocaleDateString('en-US', { year: 'numeric', month: 'short', day: 'numeric' });
    } catch (_) {
      return iso.slice(0, 10);
    }
  }

  function detectVisitorOs() {
    var ua = (navigator.userAgent || '').toLowerCase();
    if (ua.indexOf('android') !== -1) return 'android';
    if (ua.indexOf('linux') !== -1) return 'linux';
    return 'windows';
  }

  function pickAssets(release) {
    var assets = Array.isArray(release.assets) ? release.assets : [];
    var find = function (pred) { return assets.find(pred) || null; };
    return {
      exe: find(function (a) { return /\.exe$/i.test(a.name); }),
      msi: find(function (a) { return /\.msi$/i.test(a.name); }),
      apk: find(function (a) { return /\.apk$/i.test(a.name); }),
      appimage: find(function (a) { return /\.appimage$/i.test(a.name); }),
      deb: find(function (a) { return /\.deb$/i.test(a.name); }),
    };
  }

  function sanitizeGitHubUrl(rawUrl) {
    var fallback = 'https://github.com/' + REPO + '/releases';
    if (typeof rawUrl !== 'string' || !rawUrl) return fallback;
    try {
      var u = new URL(rawUrl);
      if (u.protocol !== 'https:') return fallback;
      var host = u.hostname.toLowerCase();
      if (
        host === 'github.com' ||
        host === 'objects.githubusercontent.com' ||
        host === 'release-assets.githubusercontent.com' ||
        host === 'github-releases.githubusercontent.com' ||
        host === 'codeload.github.com'
      ) {
        return u.toString();
      }
    } catch (_) {}
    return fallback;
  }

  function makeButton(href, text, cls, sizeBytes, count) {
    var wrap = document.createElement('div');
    var a = document.createElement('a');
    a.href = sanitizeGitHubUrl(href);
    a.rel = 'noopener noreferrer';
    a.className = 'btn ' + cls;
    a.textContent = text;
    wrap.appendChild(a);
    if (sizeBytes || count) {
      var meta = document.createElement('div');
      meta.className = 'dl-asset-meta';
      var left = document.createElement('span');
      left.textContent = sizeBytes ? formatMb(sizeBytes) : 'Direct installer';
      var right = document.createElement('span');
      right.textContent = count > 0 ? count + ' downloads' : 'Latest release';
      meta.appendChild(left);
      meta.appendChild(right);
      wrap.appendChild(meta);
    }
    return wrap;
  }

  function renderDownloadCards(latest) {
    var picked = pickAssets(latest);
    var tag = latest.tag_name || 'Latest';
    var totalDownloads = (latest.assets || []).reduce(function (sum, a) { return sum + (a.download_count || 0); }, 0);

    var navChip = document.getElementById('nav-version-chip');
    var heroText = document.getElementById('hero-release-text');
    var dlEm = document.getElementById('dl-version-em');
    var dlMeta = document.getElementById('dl-meta-line');
    if (navChip) navChip.textContent = tag;
    if (heroText) heroText.textContent = tag + ' · Live Release · Auto-Synced';
    if (dlEm) dlEm.textContent = tag;
    if (dlMeta) {
      dlMeta.textContent = 'Synced live from GitHub Releases · Published ' +
        formatDate(latest.published_at) +
        (totalDownloads > 0 ? ' · ' + totalDownloads + ' downloads on this version' : '');
    }

    // OS Smart CTA
    var os = detectVisitorOs();
    var smartBtn = document.getElementById('smart-download-btn');
    var smartLbl = document.getElementById('smart-download-label');
    if (smartBtn && smartLbl) {
      if (os === 'android' && picked.apk) {
        smartBtn.href = sanitizeGitHubUrl(picked.apk.browser_download_url);
        smartLbl.textContent = 'Download APK (' + tag + ')';
      } else if (os === 'linux' && (picked.appimage || picked.deb)) {
        var lx = picked.appimage || picked.deb;
        smartBtn.href = sanitizeGitHubUrl(lx.browser_download_url);
        smartLbl.textContent = 'Download for Linux (' + tag + ')';
      } else if (picked.exe || picked.msi) {
        var win = picked.exe || picked.msi;
        smartBtn.href = sanitizeGitHubUrl(win.browser_download_url);
        smartLbl.textContent = 'Download for Windows (' + tag + ')';
      } else {
        smartBtn.href = sanitizeGitHubUrl(latest.html_url || ('https://github.com/' + REPO + '/releases/latest'));
        smartLbl.textContent = 'Download ' + tag;
      }
      smartBtn.rel = 'noopener noreferrer';
    }

    // Windows container
    var winBox = document.getElementById('dl-windows');
    if (winBox) {
      winBox.replaceChildren();
      if (picked.exe) {
        winBox.appendChild(makeButton(picked.exe.browser_download_url, 'Download Setup (.exe)', 'btn-lilac', picked.exe.size, picked.exe.download_count));
      }
      if (picked.msi) {
        winBox.appendChild(makeButton(picked.msi.browser_download_url, 'Windows Installer (.msi)', 'btn-outline btn-sm', picked.msi.size, picked.msi.download_count));
      }
      if (!picked.exe && !picked.msi) {
        winBox.appendChild(makeButton(latest.html_url, 'View Windows Release', 'btn-lilac', 0, 0));
      }
    }

    // Android container
    var andBox = document.getElementById('dl-android');
    if (andBox) {
      andBox.replaceChildren();
      if (picked.apk) {
        andBox.appendChild(makeButton(picked.apk.browser_download_url, 'Download Signed APK', 'btn-teal', picked.apk.size, picked.apk.download_count));
      } else {
        andBox.appendChild(makeButton(latest.html_url, 'Check Android APK', 'btn-teal', 0, 0));
      }
    }

    // Linux container
    var linBox = document.getElementById('dl-linux');
    if (linBox) {
      linBox.replaceChildren();
      if (picked.appimage) {
        linBox.appendChild(makeButton(picked.appimage.browser_download_url, 'Download AppImage', 'btn-outline', picked.appimage.size, picked.appimage.download_count));
      }
      if (picked.deb) {
        linBox.appendChild(makeButton(picked.deb.browser_download_url, 'Download Debian (.deb)', 'btn-outline btn-sm', picked.deb.size, picked.deb.download_count));
      }
      if (!picked.appimage && !picked.deb) {
        linBox.appendChild(makeButton('https://github.com/' + REPO + '/releases', 'Open Releases (CI Building)', 'btn-outline', 0, 0));
      }
    }
  }

  function trimClean(text, maxLen) {
    var clean = (text || '').replace(/\s+/g, ' ').trim();
    if (clean.length <= maxLen) return clean;
    var cut = clean.slice(0, maxLen);
    var lastSpace = cut.lastIndexOf(' ');
    if (lastSpace > Math.floor(maxLen * 0.55)) {
      cut = cut.slice(0, lastSpace);
    }
    return cut.replace(/[.,;:\-–—]+$/, '') + '…';
  }

  function stripMdInline(line) {
    return (line || '')
      .replace(/\\n/g, ' ')
      .replace(/\*\*(.+?)\*\*/g, '$1')
      .replace(/__(.+?)__/g, '$1')
      .replace(/`([^`]+)`/g, '$1')
      .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
      .replace(/\\+/g, '')
      .replace(/\s+/g, ' ')
      .trim();
  }

  function parseReleaseBullets(body) {
    var normalized = (body || '').replace(/\\r\\n/g, '\n').replace(/\\n/g, '\n');
    var lines = normalized.split(/\r?\n/);
    var items = [];
    var sectionKind = 'update';
    var skipDownloadsSection = false;
    lines.forEach(function (raw) {
      var line = raw.trim();
      if (!line) return;
      if (/^#+\s*/.test(line)) {
        var h = line.toLowerCase();
        skipDownloadsSection = h.indexOf('download') !== -1 || h.indexOf('sha256') !== -1 || h.indexOf('checksum') !== -1;
        if (h.indexOf('fix') !== -1 || h.indexOf('bug') !== -1) sectionKind = 'fix';
        else if (h.indexOf('feature') !== -1 || h.indexOf('new') !== -1 || h.indexOf('improv') !== -1 || h.indexOf('initial') !== -1) sectionKind = 'feature';
        else sectionKind = 'update';
        return;
      }
      if (skipDownloadsSection) return;
      if (/^[-*]\s+/.test(line)) {
        var text = stripMdInline(line.replace(/^[-*]\s+/, ''));
        if (!text) return;
        // Skip duplicate raw binary file listings already rendered as footer asset badges
        if (/\.(exe|msi|apk|appimage|deb|zip)\b/i.test(text) && /^(windows|android|linux)\b/i.test(text)) {
          return;
        }
        var low = text.toLowerCase();
        var kind = sectionKind;
        if (/\b(fix|fixed|crash|resolv|broken|prevent|stuck|overflow|clipping)\b/.test(low)) kind = 'fix';
        else if (/\b(add|added|new|interactive|upgrade|built-in|support|video|multi-ai)\b/.test(low)) kind = 'feature';
        items.push({ kind: kind, text: trimClean(text, 220) });
      }
    });
    if (items.length === 0 && normalized) {
      var para = normalized
        .split('\n')
        .map(stripMdInline)
        .filter(function (s) {
          return s && !/^downloads$/i.test(s) && !/^#/.test(s) && !/\.(exe|msi|apk|zip)$/i.test(s);
        })
        .join(' ');
      if (para) {
        items.push({ kind: 'update', text: trimClean(para, 220) });
      }
    }
    return items;
  }

  function renderReleaseFeed(releases) {
    var feed = document.getElementById('releases-feed');
    if (!feed) return;
    feed.replaceChildren();

    releases.forEach(function (rel, idx) {
      var parsed = parseReleaseBullets(rel.body);
      var filtered = parsed.filter(function (item) {
        if (currentFilter === 'fixes') return item.kind === 'fix';
        if (currentFilter === 'features') return item.kind === 'feature' || item.kind === 'update';
        return true;
      });
      if (filtered.length === 0) return;

      var card = document.createElement('article');
      card.className = 'release-card' + (idx === 0 ? ' is-latest' : '');

      var top = document.createElement('div');
      top.className = 'release-card-top';

      var titleGrp = document.createElement('div');
      titleGrp.className = 'release-title-group';

      var tagSpan = document.createElement('span');
      tagSpan.className = 'release-tag';
      tagSpan.textContent = rel.tag_name;
      titleGrp.appendChild(tagSpan);

      if (idx === 0) {
        var latestSpan = document.createElement('span');
        latestSpan.className = 'latest-badge';
        latestSpan.textContent = 'Latest Release';
        titleGrp.appendChild(latestSpan);
      }

      var titleStrong = document.createElement('strong');
      titleStrong.textContent = rel.name || rel.tag_name;
      titleGrp.appendChild(titleStrong);

      var dateSpan = document.createElement('span');
      dateSpan.className = 'release-date';
      dateSpan.textContent = formatDate(rel.published_at);

      top.appendChild(titleGrp);
      top.appendChild(dateSpan);
      card.appendChild(top);

      var ul = document.createElement('ul');
      ul.className = 'release-items';
      filtered.forEach(function (item) {
        var li = document.createElement('li');
        li.className = 'release-item';
        var badge = document.createElement('span');
        badge.className = 'change-badge ' + item.kind;
        badge.textContent = item.kind === 'fix' ? 'Fix' : item.kind === 'feature' ? 'New' : 'Update';
        var txt = document.createElement('span');
        txt.textContent = item.text;
        li.appendChild(badge);
        li.appendChild(txt);
        ul.appendChild(li);
      });
      card.appendChild(ul);

      if (Array.isArray(rel.assets) && rel.assets.length > 0) {
        var footer = document.createElement('div');
        footer.className = 'release-footer-links';
        rel.assets.forEach(function (a) {
          var aEl = document.createElement('a');
          aEl.className = 'asset-mini-link';
          aEl.href = sanitizeGitHubUrl(a.browser_download_url);
          aEl.rel = 'noopener noreferrer';
          aEl.textContent = a.name + (a.size ? ' (' + formatMb(a.size) + ')' : '');
          footer.appendChild(aEl);
        });
        card.appendChild(footer);
      }

      feed.appendChild(card);
    });
  }

  // Filter buttons
  var filterPills = document.querySelectorAll('.filter-pill');
  filterPills.forEach(function (pill) {
    pill.addEventListener('click', function () {
      filterPills.forEach(function (p) { p.classList.remove('active'); });
      pill.classList.add('active');
      currentFilter = pill.getAttribute('data-filter') || 'all';
      renderReleaseFeed(cachedReleases);
    });
  });

  function applyReleases(list) {
    if (!Array.isArray(list) || list.length === 0) return;
    var clean = list.filter(function (r) { return !r.draft; });
    if (clean.length === 0) return;
    cachedReleases = clean;
    renderDownloadCards(clean[0]);
    renderReleaseFeed(clean);
  }

  // Use recent cache immediately, then refresh live from GitHub Releases API
  try {
    var rawCache = localStorage.getItem(CACHE_KEY);
    if (rawCache) {
      var parsedCache = JSON.parse(rawCache);
      if (parsedCache && parsedCache.data && Date.now() - parsedCache.ts < CACHE_TTL_MS) {
        applyReleases(parsedCache.data);
      }
    }
  } catch (_) {}

  fetch(RELEASES_API, { headers: { Accept: 'application/vnd.github+json' } })
    .then(function (resp) {
      if (!resp.ok) throw new Error('HTTP ' + resp.status);
      return resp.json();
    })
    .then(function (data) {
      applyReleases(data);
      try {
        localStorage.setItem(CACHE_KEY, JSON.stringify({ ts: Date.now(), data: data }));
      } catch (_) {}
    })
    .catch(function () {
      if (cachedReleases === FALLBACK_RELEASES) {
        applyReleases(FALLBACK_RELEASES);
      }
    });

  // ---------------------------------------------------------------------------
  // Community Reviews (Encrypted Off-GitHub Worker Backend) & Direct Support Mail
  // ---------------------------------------------------------------------------
  // Set `window.LOCAL_FLOW_API_BASE = 'https://local-flow-api.<your-subdomain>.workers.dev'`
  // (or deploy `cloudflare-worker/` and paste your Worker URL below).
  var rawApiBase = (window.LOCAL_FLOW_API_BASE || 'https://local-flow-api.sami12901.workers.dev').replace(/\/+$/, '');
  var API_BASE = /^https:\/\/[a-z0-9.-]+$/i.test(rawApiBase) ? rawApiBase : '';
  var DEVICE_ID_KEY = 'lf_device_token_v1';
  var REVIEW_LOCK_KEY = 'lf_review_submitted_v1';
  var EMAIL_HASHES_KEY = 'lf_review_email_hashes_v1';

  function readCookie(name) {
    try {
      var m = document.cookie.match(new RegExp('(?:^|;\\s*)' + name + '=([^;]+)'));
      return m ? decodeURIComponent(m[1]) : '';
    } catch (_) {
      return '';
    }
  }

  function writeCookie(name, val) {
    try {
      var secureFlag = location.protocol === 'https:' ? '; Secure' : '';
      document.cookie = name + '=' + encodeURIComponent(val) + '; path=/; max-age=31536000; SameSite=Lax' + secureFlag;
    } catch (_) {}
  }

  function getOrCreateDeviceId() {
    var existing = '';
    try { existing = localStorage.getItem(DEVICE_ID_KEY) || ''; } catch (_) {}
    if (!existing) existing = readCookie(DEVICE_ID_KEY);
    if (!existing) {
      existing =
        (window.crypto && crypto.randomUUID)
          ? crypto.randomUUID()
          : 'lfdev-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 10);
    }
    try { localStorage.setItem(DEVICE_ID_KEY, existing); } catch (_) {}
    writeCookie(DEVICE_ID_KEY, existing);
    return existing;
  }

  function isDeviceReviewLocked() {
    try {
      if (localStorage.getItem(REVIEW_LOCK_KEY) === '1') return true;
    } catch (_) {}
    return readCookie(REVIEW_LOCK_KEY) === '1';
  }

  function markDeviceReviewLocked(emailHash) {
    try { localStorage.setItem(REVIEW_LOCK_KEY, '1'); } catch (_) {}
    writeCookie(REVIEW_LOCK_KEY, '1');
    if (emailHash) {
      try {
        var list = JSON.parse(localStorage.getItem(EMAIL_HASHES_KEY) || '[]');
        if (Array.isArray(list) && list.indexOf(emailHash) === -1) {
          list.push(emailHash);
          localStorage.setItem(EMAIL_HASHES_KEY, JSON.stringify(list));
        }
      } catch (_) {}
    }
  }

  function hasLocalEmailHash(emailHash) {
    if (!emailHash) return false;
    try {
      var list = JSON.parse(localStorage.getItem(EMAIL_HASHES_KEY) || '[]');
      return Array.isArray(list) && list.indexOf(emailHash) !== -1;
    } catch (_) {
      return false;
    }
  }

  function sha256Hex(str) {
    if (!window.crypto || !crypto.subtle || !window.TextEncoder) {
      return Promise.resolve('');
    }
    var buf = new TextEncoder().encode(str);
    return crypto.subtle.digest('SHA-256', buf).then(function (hash) {
      return Array.from(new Uint8Array(hash))
        .map(function (b) { return b.toString(16).padStart(2, '0'); })
        .join('');
    });
  }

  function isValidEmailFormat(email) {
    return /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test((email || '').trim());
  }

  function compressReviewImage(file) {
    return new Promise(function (resolve, reject) {
      if (!file) { resolve(null); return; }
      if (!/^image\/(png|jpeg|jpg|webp)$/i.test(file.type)) {
        reject(new Error('Only PNG, JPEG, or WebP images are supported.'));
        return;
      }
      var reader = new FileReader();
      reader.onerror = function () { reject(new Error('Could not read selected image file.')); };
      reader.onload = function () {
        var img = new Image();
        img.onerror = function () { reject(new Error('Invalid image file.')); };
        img.onload = function () {
          var maxW = 960;
          var w = img.width || 1;
          var h = img.height || 1;
          if (w > maxW) {
            h = Math.round((h * maxW) / w);
            w = maxW;
          }
          var canvas = document.createElement('canvas');
          canvas.width = w;
          canvas.height = h;
          var ctx = canvas.getContext('2d');
          ctx.drawImage(img, 0, 0, w, h);
          var out = canvas.toDataURL('image/jpeg', 0.82);
          if (out.length > 520 * 1024) {
            out = canvas.toDataURL('image/jpeg', 0.62);
          }
          resolve(out);
        };
        img.src = reader.result;
      };
      reader.readAsDataURL(file);
    });
  }

  function setStatus(el, kind, msg) {
    if (!el) return;
    el.className = 'form-status' + (kind ? ' ' + kind : '');
    el.textContent = msg || '';
  }

  function renderReviewsList(reviews, stats) {
    var listEl = document.getElementById('reviews-list');
    var scoreEl = document.getElementById('reviews-avg-score');
    var countEl = document.getElementById('reviews-total-count');
    if (!listEl) return;

    var count = stats && typeof stats.count === 'number' ? stats.count : reviews.length;
    var avg = stats && typeof stats.average === 'number' ? stats.average : 0;
    if (scoreEl) scoreEl.textContent = avg > 0 ? avg.toFixed(1) : '0.0';
    if (countEl) countEl.textContent = count + (count === 1 ? ' verified review' : ' verified reviews');

    listEl.replaceChildren();
    if (!reviews || reviews.length === 0) {
      var empty = document.createElement('div');
      empty.className = 'release-skeleton';
      empty.textContent = API_BASE
        ? 'No user reviews yet — be the first to share your experience!'
        : 'Reviews server is ready to connect (Cloudflare Worker + D1, stored privately outside GitHub).';
      listEl.appendChild(empty);
      return;
    }

    reviews.forEach(function (rev) {
      var card = document.createElement('article');
      card.className = 'review-item-card';

      var top = document.createElement('div');
      top.className = 'review-item-top';

      var author = document.createElement('div');
      author.className = 'review-author';

      var avatar = document.createElement('span');
      avatar.className = 'review-avatar';
      avatar.textContent = (rev.display_name || 'U').trim().charAt(0).toUpperCase();

      var meta = document.createElement('div');
      var nameEl = document.createElement('strong');
      nameEl.textContent = rev.display_name || 'Local Flow User';

      var verifiedEl = document.createElement('span');
      verifiedEl.className = 'review-verified-badge';
      verifiedEl.style.marginLeft = '8px';
      verifiedEl.textContent = 'Email Verified ✓';

      var dateEl = document.createElement('div');
      dateEl.className = 'avg-count';
      dateEl.textContent = formatDate(rev.created_at);

      meta.appendChild(nameEl);
      meta.appendChild(verifiedEl);
      meta.appendChild(dateEl);
      author.appendChild(avatar);
      author.appendChild(meta);

      var stars = document.createElement('div');
      stars.className = 'review-stars';
      var rNum = Math.max(1, Math.min(5, Number(rev.rating || 5)));
      stars.textContent = '★★★★★'.slice(0, rNum) + '☆☆☆☆☆'.slice(0, 5 - rNum);
      stars.setAttribute('aria-label', rNum + ' out of 5 stars');

      top.appendChild(author);
      top.appendChild(stars);
      card.appendChild(top);

      var comment = document.createElement('p');
      comment.className = 'review-comment';
      comment.textContent = rev.comment || '';
      card.appendChild(comment);

      if (rev.image_data && /^data:image\/(png|jpeg|jpg|webp);base64,[A-Za-z0-9+/=]+$/.test(rev.image_data)) {
        var img = document.createElement('img');
        img.className = 'review-thumb';
        img.src = rev.image_data;
        img.alt = 'User review attachment';
        img.addEventListener('click', function () {
          var lb = document.getElementById('image-lightbox');
          var lbImg = document.getElementById('lightbox-img');
          if (lb && lbImg) {
            lbImg.src = rev.image_data;
            lb.hidden = false;
          }
        });
        card.appendChild(img);
      }

      listEl.appendChild(card);
    });
  }

  // Lightbox controls
  var lbEl = document.getElementById('image-lightbox');
  var lbClose = document.getElementById('lightbox-close');
  if (lbClose && lbEl) {
    lbClose.addEventListener('click', function () { lbEl.hidden = true; });
    lbEl.addEventListener('click', function (ev) {
      if (ev.target === lbEl) lbEl.hidden = true;
    });
  }

  // Review form state & handlers
  var deviceToken = getOrCreateDeviceId();
  var selectedRating = 5;
  var pendingImageDataUrl = null;
  var reviewForm = document.getElementById('review-form');
  var reviewLockBox = document.getElementById('review-device-locked');
  var reviewStatusEl = document.getElementById('review-form-status');

  function applyDeviceLockUi() {
    if (!reviewForm || !reviewLockBox) return;
    if (isDeviceReviewLocked()) {
      reviewLockBox.hidden = false;
      reviewForm.querySelectorAll('input, textarea, button[type="submit"]').forEach(function (el) {
        el.disabled = true;
      });
    }
  }
  applyDeviceLockUi();

  document.querySelectorAll('#review-star-picker .star-btn').forEach(function (btn) {
    btn.addEventListener('click', function () {
      selectedRating = Number(btn.getAttribute('data-star') || 5);
      document.querySelectorAll('#review-star-picker .star-btn').forEach(function (b) {
        var s = Number(b.getAttribute('data-star') || 0);
        b.classList.toggle('active', s <= selectedRating);
      });
    });
  });

  var revImgInput = document.getElementById('rev-image-input');
  var revImgClear = document.getElementById('rev-image-clear');
  var revImgWrap = document.getElementById('rev-image-preview-wrap');
  var revImgPrev = document.getElementById('rev-image-preview');
  if (revImgInput) {
    revImgInput.addEventListener('change', function () {
      var file = revImgInput.files && revImgInput.files[0];
      if (!file) return;
      compressReviewImage(file)
        .then(function (dataUrl) {
          pendingImageDataUrl = dataUrl;
          if (revImgPrev) revImgPrev.src = dataUrl;
          if (revImgWrap) revImgWrap.hidden = false;
          if (revImgClear) revImgClear.hidden = false;
          setStatus(reviewStatusEl, 'info', 'Image ready (compressed cleanly for fast loading).');
        })
        .catch(function (err) {
          pendingImageDataUrl = null;
          setStatus(reviewStatusEl, 'error', err.message || 'Image upload failed.');
        });
    });
  }
  if (revImgClear) {
    revImgClear.addEventListener('click', function () {
      pendingImageDataUrl = null;
      if (revImgInput) revImgInput.value = '';
      if (revImgWrap) revImgWrap.hidden = true;
      if (revImgClear) revImgClear.hidden = true;
    });
  }

  function loadPublicReviews() {
    if (!API_BASE) {
      renderReviewsList([], { count: 0, average: 0 });
      return;
    }
    fetch(API_BASE + '/api/reviews', { headers: { Accept: 'application/json' } })
      .then(function (r) { return r.json(); })
      .then(function (data) {
        renderReviewsList(data.reviews || [], data.stats || { count: 0, average: 0 });
      })
      .catch(function () {
        renderReviewsList([], { count: 0, average: 0 });
      });
  }
  loadPublicReviews();

  if (reviewForm) {
    reviewForm.addEventListener('submit', function (ev) {
      ev.preventDefault();
      if (isDeviceReviewLocked()) {
        setStatus(reviewStatusEl, 'error', 'This device has already submitted a review.');
        return;
      }
      var name = (document.getElementById('rev-name') || {}).value || '';
      var email = (document.getElementById('rev-email') || {}).value || '';
      var comment = (document.getElementById('rev-comment') || {}).value || '';
      var hp = (document.getElementById('review-hp') || {}).value || '';

      if (name.trim().length < 2) {
        setStatus(reviewStatusEl, 'error', 'Please enter your name (at least 2 characters).');
        return;
      }
      if (!isValidEmailFormat(email)) {
        setStatus(reviewStatusEl, 'error', 'Please enter a valid email address for local verification.');
        return;
      }
      if (comment.trim().length < 8) {
        setStatus(reviewStatusEl, 'error', 'Please write at least 8 characters in your review.');
        return;
      }
      if (!API_BASE) {
        setStatus(
          reviewStatusEl,
          'error',
          'Reviews server is not connected yet — connect the Cloudflare Worker URL to publish reviews privately outside GitHub.'
        );
        return;
      }

      var submitBtn = document.getElementById('rev-submit-btn');
      if (submitBtn) submitBtn.disabled = true;
      setStatus(reviewStatusEl, 'info', 'Verifying email & device securely…');

      sha256Hex('rev:' + email.trim().toLowerCase()).then(function (localEmailHash) {
        if (hasLocalEmailHash(localEmailHash)) {
          if (submitBtn) submitBtn.disabled = false;
          setStatus(reviewStatusEl, 'error', 'A review with this email has already been submitted.');
          return;
        }
        fetch(API_BASE + '/api/reviews', {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            'X-Device-Token': deviceToken,
          },
          body: JSON.stringify({
            display_name: name.trim(),
            email: email.trim().toLowerCase(),
            rating: selectedRating,
            comment: comment.trim(),
            image_data: pendingImageDataUrl,
            device_id: deviceToken,
            website_hp: hp,
          }),
        })
          .then(function (resp) {
            return resp.json().then(function (data) { return { status: resp.status, data: data }; });
          })
          .then(function (res) {
            if (submitBtn) submitBtn.disabled = false;
            if (res.status >= 400) {
              if (res.status === 409) {
                markDeviceReviewLocked(localEmailHash);
                applyDeviceLockUi();
              }
              setStatus(reviewStatusEl, 'error', (res.data && res.data.error) || 'Could not publish review.');
              return;
            }
            markDeviceReviewLocked(localEmailHash);
            applyDeviceLockUi();
            setStatus(reviewStatusEl, 'success', 'Thank you! Your verified review is now live.');
            loadPublicReviews();
          })
          .catch(function () {
            if (submitBtn) submitBtn.disabled = false;
            setStatus(reviewStatusEl, 'error', 'Network error reaching the encrypted review server.');
          });
      });
    });
  }

  // Support Form (Encrypted Direct Mail via Worker)
  var supportForm = document.getElementById('support-form');
  var supportStatusEl = document.getElementById('support-form-status');
  if (supportForm) {
    supportForm.addEventListener('submit', function (ev) {
      ev.preventDefault();
      var name = (document.getElementById('sup-name') || {}).value || '';
      var email = (document.getElementById('sup-email') || {}).value || '';
      var platform = (document.getElementById('sup-platform') || {}).value || 'Android';
      var category = (document.getElementById('sup-category') || {}).value || 'General Question';
      var message = (document.getElementById('sup-message') || {}).value || '';
      var hp = (document.getElementById('support-hp') || {}).value || '';

      if (name.trim().length < 2) {
        setStatus(supportStatusEl, 'error', 'Please enter your name.');
        return;
      }
      if (!isValidEmailFormat(email)) {
        setStatus(supportStatusEl, 'error', 'Please enter a valid email address so we can reply.');
        return;
      }
      if (message.trim().length < 10) {
        setStatus(supportStatusEl, 'error', 'Please describe your issue (at least 10 characters).');
        return;
      }
      if (!API_BASE) {
        setStatus(
          supportStatusEl,
          'error',
          'Direct support mail server is not connected yet — connect the Cloudflare Worker with your destination email secret to send directly.'
        );
        return;
      }

      var supBtn = document.getElementById('sup-submit-btn');
      if (supBtn) supBtn.disabled = true;
      setStatus(supportStatusEl, 'info', 'Encrypting & sending directly to developer support…');

      fetch(API_BASE + '/api/support', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'X-Device-Token': deviceToken,
        },
        body: JSON.stringify({
          name: name.trim(),
          email: email.trim().toLowerCase(),
          platform: platform,
          category: category,
          message: message.trim(),
          device_id: deviceToken,
          website_hp: hp,
        }),
      })
        .then(function (resp) {
          return resp.json().then(function (data) { return { status: resp.status, data: data }; });
        })
        .then(function (res) {
          if (supBtn) supBtn.disabled = false;
          if (res.status >= 400) {
            setStatus(supportStatusEl, 'error', (res.data && res.data.error) || 'Failed to deliver support mail.');
            return;
          }
          supportForm.reset();
          setStatus(
            supportStatusEl,
            'success',
            'Support message sent directly to our inbox (Ticket ' + ((res.data && res.data.ticket_id) || '') + ').'
          );
        })
        .catch(function () {
          if (supBtn) supBtn.disabled = false;
          setStatus(supportStatusEl, 'error', 'Network error contacting the support mail server.');
        });
    });
  }

  // Interactive Motion-Graphics How-to-Use Guide (with Skip / Minimize persistence)
  (function initHowToUseGuide() {
    var bodyEl = document.getElementById('guide-body');
    var collapsedEl = document.getElementById('guide-collapsed-banner');
    var toggleBtn = document.getElementById('toggle-guide-btn');
    var reopenBtn = document.getElementById('reopen-guide-btn');
    var skipLink = document.getElementById('skip-guide-link');
    var tabBtns = document.querySelectorAll('[data-guide-tab]');

    var guides = {
      desktop: {
        pill: 'Listening… (EN + বাংলা)',
        meta: 'Instant Cursor Paste + Action Chips · PC',
        text: '"হ্যালো, let\'s ship Local Flow v0.4.1 today।"',
        steps: [
          ['Download 1 Free Model', 'Open Settings → Models and grab Bangla Whisper Small (175 MB) or Medium Q6_K (610 MB, recommended), Qwen3 1.7B, plus Multilingual E5 Small (126 MB) for Knowledge Base search.'],
          ['Translate, Style & Transform', 'Use Live Translate (বাংলা ⇄ EN), বাংলা শুদ্ধি, Transforms Studio (rules + LCS diff), or 1-tap Flow Bar Action Chips with full Undo.'],
          ['Hold Ctrl+Win & Speak', 'Hold Ctrl+Win in any app (or configure up to 4 bindings/action in Shortcuts v2), then search dictations, notes, and meetings offline or via opt-in Local MCP.']
        ]
      },
      android: {
        pill: 'Android Bubble Listening…',
        meta: 'Overlay Bubble, Clipboard & Voice IME',
        text: '"আজকের মিটিং নোটস ready, অটোমেটিক কপি হয়েছে।"',
        steps: [
          ['Install Signed APK', 'Download Local Flow APK below and allow Microphone permission on the quick in-app prompt. Signed builds upgrade cleanly over v0.2.4+.'],
          ['Download Mobile Model', 'Fetch Whisper Tiny (32 MB), Base (60 MB), or Bangla Whisper Small (175 MB) once in Settings → Models.'],
          ['Use Bubble or Voice Keyboard', 'Tap the auto-waking Overlay Bubble or switch to the Local Flow Voice Keyboard IME (EN/বাংলা + Style pills, light/dark mode, and password-field auto-paste safety).']
        ]
      },
      video: {
        pill: 'Streaming Live Transcript & Ask Skills…',
        meta: 'Video, Otter/Granola/SRT/VTT & .ics',
        text: '## Decisions Made · Discussion · Next Steps (কাল 9 AM)',
        steps: [
          ['Live Record or Import Anything', 'Record live with ~12s streaming transcripts, share audio/video from Android, or import MP4/MKV/WebM/MP3/WAV plus Otter, Granola, SRT & VTT files.'],
          ['Rename Speakers & Run Ask Skills', 'Click speaker chips to rename, @mention Contacts, run reusable Markdown Ask Skills, and export RFC 5545 .ics deadlines to your calendar.'],
          ['Ask Everything (Local RAG)', 'Switch Ask AI to Everything (KB) for multi-turn cited Q&A across dictations, Markdown Scratchpad notes & meetings.']
        ]
      }
    };

    function applyCollapsed(isHidden) {
      if (!bodyEl || !collapsedEl) return;
      bodyEl.hidden = !!isHidden;
      collapsedEl.hidden = !isHidden;
      try {
        if (isHidden) localStorage.setItem('lf_skip_guide', '1');
        else localStorage.removeItem('lf_skip_guide');
      } catch (e) {}
    }

    try {
      if (localStorage.getItem('lf_skip_guide') === '1') {
        applyCollapsed(true);
      }
    } catch (e) {}

    if (toggleBtn) {
      toggleBtn.addEventListener('click', function () {
        applyCollapsed(true);
      });
    }
    if (reopenBtn) {
      reopenBtn.addEventListener('click', function () {
        applyCollapsed(false);
      });
    }
    if (skipLink) {
      skipLink.addEventListener('click', function () {
        try { localStorage.setItem('lf_skip_guide', '1'); } catch (e) {}
      });
    }

    function setGuideTab(key) {
      var data = guides[key] || guides.desktop;
      tabBtns.forEach(function (btn) {
        var active = btn.getAttribute('data-guide-tab') === key;
        btn.classList.toggle('active', active);
        btn.setAttribute('aria-selected', active ? 'true' : 'false');
      });
      var pill = document.getElementById('guide-pill-label');
      var meta = document.getElementById('guide-output-meta');
      var text = document.getElementById('guide-output-text');
      if (pill) pill.textContent = data.pill;
      if (meta) meta.textContent = data.meta;
      if (text) text.textContent = data.text;
      for (var i = 0; i < 3; i++) {
        var tEl = document.getElementById('guide-s' + (i + 1) + '-title');
        var dEl = document.getElementById('guide-s' + (i + 1) + '-desc');
        if (tEl && data.steps[i]) tEl.textContent = data.steps[i][0];
        if (dEl && data.steps[i]) dEl.textContent = data.steps[i][1];
      }
    }

    tabBtns.forEach(function (btn) {
      btn.addEventListener('click', function () {
        setGuideTab(btn.getAttribute('data-guide-tab'));
      });
    });
  })();

  // Release Film Showcase Controls & Interactive Chapter Seeking
  (function initShowcasePlayer() {
    var video = document.getElementById('showcase-video');
    if (!video) return;

    var playBtn = document.getElementById('showcase-play-btn');
    var playLabel = document.getElementById('showcase-play-label');
    var iconPause = document.getElementById('showcase-icon-pause');
    var iconPlay = document.getElementById('showcase-icon-play');
    var fsBtn = document.getElementById('showcase-fullscreen-btn');
    var progressBar = document.getElementById('showcase-progress');
    var progressFill = document.getElementById('showcase-progress-fill');
    var chapters = Array.prototype.slice.call(document.querySelectorAll('.chapter-pill'));

    function syncPlayUi() {
      var paused = video.paused;
      if (playLabel) playLabel.textContent = paused ? 'Play' : 'Pause';
      if (playBtn) playBtn.setAttribute('aria-label', paused ? 'Play video' : 'Pause video');
      if (iconPause) iconPause.hidden = paused;
      if (iconPlay) iconPlay.hidden = !paused;
    }

    function togglePlay() {
      if (video.paused) {
        var p = video.play();
        if (p && p.catch) p.catch(function () {});
      } else {
        video.pause();
      }
    }

    if (playBtn) playBtn.addEventListener('click', togglePlay);
    video.addEventListener('click', togglePlay);
    video.addEventListener('play', syncPlayUi);
    video.addEventListener('pause', syncPlayUi);

    if (fsBtn) {
      fsBtn.addEventListener('click', function () {
        if (video.requestFullscreen) video.requestFullscreen();
        else if (video.webkitEnterFullscreen) video.webkitEnterFullscreen();
      });
    }

    if (progressBar) {
      progressBar.addEventListener('click', function (ev) {
        if (!video.duration || !isFinite(video.duration)) return;
        var rect = progressBar.getBoundingClientRect();
        var ratio = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
        video.currentTime = ratio * video.duration;
      });
    }

    chapters.forEach(function (btn) {
      btn.addEventListener('click', function () {
        var t = parseFloat(btn.getAttribute('data-seek') || '0');
        if (isFinite(t)) {
          video.currentTime = t;
          var p = video.play();
          if (p && p.catch) p.catch(function () {});
        }
      });
    });

    video.addEventListener('timeupdate', function () {
      var now = video.currentTime || 0;
      var dur = video.duration && isFinite(video.duration) ? video.duration : 29;
      var pct = Math.max(0, Math.min(100, (now / dur) * 100));
      if (progressFill) progressFill.style.width = pct.toFixed(2) + '%';
      if (progressBar) progressBar.setAttribute('aria-valuenow', String(Math.round(pct)));

      chapters.forEach(function (btn) {
        var start = parseFloat(btn.getAttribute('data-seek') || '0');
        var end = parseFloat(btn.getAttribute('data-end') || '29');
        var active = now >= start && now < end;
        btn.classList.toggle('active', active);
      });
    });

    try {
      if (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
        video.removeAttribute('autoplay');
        video.pause();
      }
    } catch (e) {}
    syncPlayUi();
  })();

  // Interactive 5 Major Updates Showcase (v0.4.0 - v0.4.1)
  (function initUpdatesShowcase() {
    var tabs = document.querySelectorAll('[data-update-tab]');
    var badgeEl = document.getElementById('update-panel-badge');
    var titleEl = document.getElementById('update-panel-title');
    var descEl = document.getElementById('update-panel-desc');
    if (!tabs.length || !badgeEl || !titleEl || !descEl) return;

    var UPDATES = {
      u1: {
        badge: 'v0.4.0 · Update 1',
        title: 'Local বাংলা Voice Engine & Audio Pipeline Overhaul',
        desc: 'Unicode NFC + Nukta precomposition, anti-aliased windowed sinc resampling, pure-Rust AdaptiveVad, 25s overlapping long-audio chunking, and verified Apache-2.0 Bengali GGML models (Small 175 MB, Tugstugi 539 MB, Q6_K 610 MB ★, Q8_0 786 MB) with streaming SHA-256 checks.',
      },
      u2: {
        badge: 'v0.4.0 · Update 2',
        title: 'Audio Playback, Dictionary Suggestions, Rich Snippets & Shortcuts v2',
        desc: 'Date-grouped History with inline audio playback (14-day retention) & Flag/Retry, opt-in Dictionary Suggestions + RFC-4180 CSV import/export, multiline Rich-text Snippets, Shortcuts v2 (up to 4 bindings/action + conflict checks), Gemini & Claude BYOK presets, and sensitive-field privacy guards.',
      },
      u3: {
        badge: 'v0.4.0 · Update 3',
        title: 'Hub Shell Overhaul, Style v2, Transforms Studio & Insights ("Your Flow")',
        desc: 'Matte dark/ivory Hub shell, EN + বাংলা Style v2 bubble previews, Transforms Studio (Opt in, keycap badges, Auto Apply, 5 Base Polish + custom rules, 5 writing samples & LCS Diff), 12-week Insights heatmap + WPM gauge + private SVG Share Card, and theme-aware draggable Flow Bar v2.',
      },
      u4: {
        badge: 'v0.4.1 · Update 4',
        title: 'Live Notetaker v2, Contacts/@mentions, Ask Skills & Local MCP Server',
        desc: 'Live ~12s streaming meeting transcripts, inline speaker rename, structured Decisions / Discussion / Next Steps summaries, Contacts/@mentions, reusable Markdown Ask Skills, multi-turn Ask Anything, Otter/Granola/SRT/VTT import, Scratchpad Markdown & Undo/Diff fixes, and opt-in 127.0.0.1 HTTP JSON-RPC 2.0 MCP Server (meetings/skills only, Bearer auth).',
      },
      u5: {
        badge: 'v0.4.1 · Update 5',
        title: 'Android Bubble/IME Reliability, AudioFocus & Docs Release Packaging',
        desc: 'Auto-waking 10-min Android bubble snooze, persisted edge/Y & rotation clamp, shake-to-wake debounce, START_STICKY, Voice Keyboard IME password-field auto-paste block, EN/বাংলা + Style pills, light/dark mode, AudioFocus/BT SCO, silent-mic detector, ACTION_SEND share-to-Notetaker, and deduplicated v0.4.1 release docs.',
      },
    };

    tabs.forEach(function (btn) {
      btn.addEventListener('click', function () {
        var key = btn.getAttribute('data-update-tab');
        var item = UPDATES[key];
        if (!item) return;
        tabs.forEach(function (t) {
          var active = t === btn;
          t.classList.toggle('active', active);
          t.setAttribute('aria-selected', active ? 'true' : 'false');
        });
        badgeEl.textContent = item.badge;
        titleEl.textContent = item.title;
        descEl.textContent = item.desc;
      });
    });
  })();
})();
