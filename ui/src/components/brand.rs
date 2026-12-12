use leptos::prelude::*;

/// Transparent PNG wordmark — no baked squircle, so the desktop shows through
/// exactly like a native floating bar instead of a foreign app icon.
#[component]
pub fn FlowMark(
    #[prop(default = 18)] size: u32,
    #[prop(default = "light")] tone: &'static str,
) -> impl IntoView {
    let src = if tone == "dark" {
        "assets/png/flow-mark-dark-128.png"
    } else {
        "assets/png/flow-mark-light-128.png"
    };
    view! {
        <img
            class="flow-mark"
            src=src
            width=size
            height=size
            alt="Local Flow"
            draggable="false"
        />
    }
}

/// Professional Apple-style squircle app logo mark (used in the Hub chrome).
#[component]
pub fn FlowLogoMark(#[prop(default = 28)] size: u32) -> impl IntoView {
    view! {
        <svg
            class="flow-logo"
            width=size
            height=size
            viewBox="0 0 512 512"
            fill="none"
            xmlns="http://www.w3.org/2000/svg"
            aria-label="Local Flow App Logo"
        >
            <defs>
                <linearGradient id="lfBgGrad" x1="64" y1="32" x2="448" y2="480" gradientUnits="userSpaceOnUse">
                    <stop offset="0%" stop-color="#076651" />
                    <stop offset="55%" stop-color="#054D3D" />
                    <stop offset="100%" stop-color="#022E24" />
                </linearGradient>
                <linearGradient id="lfCenterBar" x1="256" y1="120" x2="256" y2="392" gradientUnits="userSpaceOnUse">
                    <stop offset="0%" stop-color="#FFFFFF" />
                    <stop offset="55%" stop-color="#E8D5FF" />
                    <stop offset="100%" stop-color="#D4B2FF" />
                </linearGradient>
            </defs>
            <path
                d="M256 24C392 24 440 24 464 48C488 72 488 120 488 256C488 392 488 440 464 464C440 488 392 488 256 488C120 488 72 488 48 464C24 440 24 392 24 256C24 120 24 72 48 48C72 24 120 24 256 24Z"
                fill="url(#lfBgGrad)"
            />
            <path
                d="M256 29C388 29 435 29 459 53C483 77 483 124 483 256C483 388 483 435 459 459C435 483 388 483 256 483C124 483 77 483 53 459C29 435 29 388 29 256C29 124 29 77 53 53C77 29 124 29 256 29Z"
                stroke="#FDFBF2"
                stroke-opacity="0.22"
                stroke-width="6"
            />
            <rect x="116" y="210" width="32" height="92" rx="16" fill="#FDFBF2" fill-opacity="0.92" />
            <rect x="174" y="162" width="34" height="188" rx="17" fill="#FDFBF2" />
            <rect x="236" y="114" width="40" height="284" rx="20" fill="url(#lfCenterBar)" />
            <rect x="304" y="168" width="34" height="176" rx="17" fill="#FDFBF2" />
            <rect x="364" y="216" width="32" height="80" rx="16" fill="#FDFBF2" fill-opacity="0.92" />
            <path d="M380 120L385.5 134.5L400 140L385.5 145.5L380 160L374.5 145.5L360 140L374.5 134.5L380 120Z" fill="#E8D5FF" />
        </svg>
    }
}

/// Four-point editorial sparkle glyph for Command Mode & AI Transforms.
#[component]
pub fn SparkleMark(#[prop(default = 16)] size: u32) -> impl IntoView {
    view! {
        <svg width=size height=size viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 2L14.4 9.6L22 12L14.4 14.4L12 22L9.6 14.4L2 12L9.6 9.6L12 2Z" />
        </svg>
    }
}

/// Small microphone glyph used by the Flow Bar, in the same stroke weight as the mark.
#[component]
pub fn MicMark(#[prop(default = 16)] size: u32) -> impl IntoView {
    view! {
        <svg width=size height=size viewBox="0 0 24 24" fill="none"
            stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
            <rect x="9" y="2.5" width="6" height="11" rx="3" />
            <path d="M5.5 11.5a6.5 6.5 0 0 0 13 0" />
            <path d="M12 18v3.5" />
        </svg>
    }
}
