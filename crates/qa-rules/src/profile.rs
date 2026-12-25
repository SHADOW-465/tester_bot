//! App types, risk factors, score and tier.

use std::collections::BTreeSet;

use qa_core::types::{AppType, Factor, Profile, Severity, Tier};
use serde::{Deserialize, Serialize};

/// Something the crawler saw. The crawler (#9) decides how to spot each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// Any form at all.
    Form,
    /// A form for posts or comments.
    PostOrCommentForm,
    /// A login form.
    LoginForm,
    /// A cookie that looks like a session.
    SessionCookie,
    /// A cart or checkout page.
    CartOrCheckout,
    /// Responses in JSON.
    JsonResponses,
    /// An `OpenAPI` file in the project folder.
    OpenApiFile,
    /// Routes under `/admin`.
    AdminRoutes,
    /// Words such as "admin" or "role" in the interface.
    RoleWords,
    /// A file upload field.
    FileUpload,
    /// Fields for personal data such as name, address or phone.
    PersonalDataFields,
    /// Scripts loaded from other sites.
    ThirdPartyScripts,
    /// Signs of several customers sharing the app, such as an organization switcher.
    MultiTenant,
}

/// What the crawler found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    /// The signals it saw.
    pub signals: BTreeSet<Signal>,
    /// Every host the pages sent requests to, allowed or not.
    pub hosts: BTreeSet<String>,
}

/// Payment providers. A request to one of these, or a subdomain, means the app takes payments.
const PAYMENT_HOSTS: [&str; 24] = [
    "stripe.com",
    "stripe.network",
    "paypal.com",
    "paypalobjects.com",
    "braintreegateway.com",
    "braintree-api.com",
    "adyen.com",
    "adyenpayments.com",
    "checkout.com",
    "squareup.com",
    "squarecdn.com",
    "paddle.com",
    "lemonsqueezy.com",
    "klarna.com",
    "mollie.com",
    "authorize.net",
    "razorpay.com",
    "cashfree.com",
    "payu.in",
    "ccavenue.com",
    "instamojo.com",
    "phonepe.com",
    "paytm.in",
    "pay.google.com",
];

/// True for a payment provider's host or one of its subdomains.
#[must_use]
pub fn is_payment_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    PAYMENT_HOSTS.iter().any(|provider| {
        host == *provider
            || host
                .strip_suffix(provider)
                .is_some_and(|rest| rest.ends_with('.'))
    })
}

/// The app types the crawler's findings point to (`plan_v3` section 2). An app can be several.
#[must_use]
pub fn detect_app_types(observed: &Observed) -> BTreeSet<AppType> {
    let has = |signal| observed.signals.contains(&signal);
    let payments = observed.hosts.iter().any(|host| is_payment_host(host));
    let forms = has(Signal::Form)
        || has(Signal::PostOrCommentForm)
        || has(Signal::LoginForm)
        || has(Signal::FileUpload);
    [
        (!forms, AppType::Static),
        (has(Signal::PostOrCommentForm), AppType::Content),
        (
            has(Signal::LoginForm) || has(Signal::SessionCookie),
            AppType::Saas,
        ),
        (has(Signal::CartOrCheckout) || payments, AppType::Shop),
        (
            has(Signal::JsonResponses) || has(Signal::OpenApiFile),
            AppType::Api,
        ),
        (
            has(Signal::AdminRoutes) || has(Signal::RoleWords),
            AppType::Admin,
        ),
    ]
    .into_iter()
    .filter_map(|(found, app_type)| found.then_some(app_type))
    .collect()
}

/// The risk factors the crawler's findings point to.
#[must_use]
pub fn detect_factors(observed: &Observed) -> BTreeSet<Factor> {
    let has = |signal| observed.signals.contains(&signal);
    let payments = observed.hosts.iter().any(|host| is_payment_host(host));
    [
        (
            has(Signal::LoginForm) || has(Signal::SessionCookie),
            Factor::Login,
        ),
        (has(Signal::PersonalDataFields), Factor::Pii),
        (payments, Factor::Payments),
        (has(Signal::FileUpload), Factor::FileUpload),
        (has(Signal::PostOrCommentForm), Factor::UserContent),
        (has(Signal::AdminRoutes), Factor::AdminArea),
        (
            has(Signal::JsonResponses) || has(Signal::OpenApiFile),
            Factor::PublicApi,
        ),
        (has(Signal::ThirdPartyScripts), Factor::ThirdPartyScripts),
        (has(Signal::MultiTenant), Factor::MultiTenant),
    ]
    .into_iter()
    .filter_map(|(found, factor)| found.then_some(factor))
    .collect()
}

/// How much a factor adds to the risk score.
#[must_use]
pub const fn weight(factor: Factor) -> u32 {
    match factor {
        Factor::Payments | Factor::MultiTenant => 3,
        Factor::Login
        | Factor::Pii
        | Factor::FileUpload
        | Factor::UserContent
        | Factor::AdminArea => 2,
        Factor::PublicApi | Factor::ThirdPartyScripts => 1,
    }
}

/// The tier for a score. Payments or multi-tenant means L3 whatever the score.
#[must_use]
pub fn tier_for(score: u32, factors: &BTreeSet<Factor>) -> Tier {
    if factors.contains(&Factor::Payments) || factors.contains(&Factor::MultiTenant) {
        return Tier::L3;
    }
    match score {
        0..=2 => Tier::L1,
        3..=6 => Tier::L2,
        _ => Tier::L3,
    }
}

/// The profile from what the doc declares and what the crawler saw. Both are kept:
/// a declared factor can add to the score but never removes a detected one.
#[must_use]
pub fn profile(
    declared_types: &[AppType],
    declared_factors: &[Factor],
    observed: &Observed,
) -> Profile {
    let mut app_types: BTreeSet<AppType> = declared_types.iter().copied().collect();
    app_types.extend(detect_app_types(observed));
    let mut factors: BTreeSet<Factor> = declared_factors.iter().copied().collect();
    factors.extend(detect_factors(observed));
    let score = factors.iter().map(|factor| weight(*factor)).sum();
    Profile {
        app_types,
        tier: tier_for(score, &factors),
        factors,
        score,
    }
}

/// The rule packs for a set of app types. `base` is always included.
#[must_use]
pub fn packs_for(app_types: &BTreeSet<AppType>) -> BTreeSet<&'static str> {
    let mut packs = BTreeSet::from(["base"]);
    for app_type in app_types {
        packs.extend(match app_type {
            AppType::Static => &[][..],
            AppType::Content => &["ugc"][..],
            AppType::Saas => &["auth"][..],
            AppType::Shop => &["auth", "commerce"][..],
            AppType::Api => &["api"][..],
            AppType::Admin => &["auth", "access"][..],
        });
    }
    packs
}

/// The rest of the tier table in `plan_v3` section 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierPolicy {
    /// The lowest severity that fails the run.
    pub fail_threshold: Severity,
    /// Retries allowed on a flaky step.
    pub retries: u8,
    /// Negative cases each P0 flow needs, besides its happy path.
    pub p0_negative_cases: u8,
    /// Whether each P0 flow must also assert there are no console errors.
    pub p0_no_console_errors: bool,
}

impl TierPolicy {
    /// The policy for a tier.
    #[must_use]
    pub fn for_tier(tier: Tier) -> Self {
        let (retries, p0_negative_cases, p0_no_console_errors) = match tier {
            Tier::L1 => (2, 0, false),
            Tier::L2 => (1, 1, false),
            Tier::L3 => (0, 2, true),
        };
        Self {
            fail_threshold: tier.fail_threshold(),
            retries,
            p0_negative_cases,
            p0_no_console_errors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(signals: &[Signal], hosts: &[&str]) -> Observed {
        Observed {
            signals: signals.iter().copied().collect(),
            hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        }
    }

    fn types(list: &[AppType]) -> BTreeSet<AppType> {
        list.iter().copied().collect()
    }

    #[test]
    fn c2_1_app_types_are_detected_and_can_be_several() {
        assert_eq!(detect_app_types(&seen(&[], &[])), types(&[AppType::Static]));
        assert_eq!(
            detect_app_types(&seen(&[Signal::PostOrCommentForm], &[])),
            types(&[AppType::Content])
        );
        assert_eq!(
            detect_app_types(&seen(&[Signal::SessionCookie], &[])),
            types(&[AppType::Static, AppType::Saas]),
            "a session cookie without forms"
        );
        assert_eq!(
            detect_app_types(&seen(
                &[
                    Signal::LoginForm,
                    Signal::AdminRoutes,
                    Signal::JsonResponses
                ],
                &[]
            )),
            types(&[AppType::Saas, AppType::Admin, AppType::Api])
        );
        assert_eq!(
            detect_app_types(&seen(&[Signal::Form], &["js.stripe.com"])),
            types(&[AppType::Shop])
        );
        assert_eq!(
            detect_app_types(&seen(
                &[
                    Signal::Form,
                    Signal::CartOrCheckout,
                    Signal::OpenApiFile,
                    Signal::RoleWords
                ],
                &[]
            )),
            types(&[AppType::Shop, AppType::Api, AppType::Admin])
        );
    }

    #[test]
    fn c2_2_packs_per_type() {
        let packs = |list: &[AppType]| packs_for(&types(list)).into_iter().collect::<Vec<_>>();
        assert_eq!(packs(&[]), ["base"]);
        assert_eq!(packs(&[AppType::Static]), ["base"]);
        assert_eq!(packs(&[AppType::Content]), ["base", "ugc"]);
        assert_eq!(packs(&[AppType::Saas]), ["auth", "base"]);
        assert_eq!(packs(&[AppType::Shop]), ["auth", "base", "commerce"]);
        assert_eq!(packs(&[AppType::Api]), ["api", "base"]);
        assert_eq!(packs(&[AppType::Admin]), ["access", "auth", "base"]);
        assert_eq!(
            packs(&[AppType::Content, AppType::Shop, AppType::Api]),
            ["api", "auth", "base", "commerce", "ugc"]
        );
    }

    #[test]
    fn c2_3_declared_factors_add_but_never_cancel() {
        let observed = seen(&[Signal::LoginForm, Signal::FileUpload], &[]);
        let p = profile(&[AppType::Saas], &[Factor::Pii], &observed);
        let expected: BTreeSet<Factor> = [Factor::Login, Factor::FileUpload, Factor::Pii].into();
        assert_eq!(p.factors, expected);
        assert_eq!(p.score, 6);
        assert_eq!(p.tier, Tier::L2);
        assert!(p.app_types.contains(&AppType::Saas));

        let none_declared = profile(&[AppType::Static], &[], &observed);
        assert!(
            none_declared.factors.contains(&Factor::Login),
            "detected factors stay"
        );
        assert!(
            none_declared.app_types.contains(&AppType::Saas),
            "detected types stay"
        );
    }

    #[test]
    fn c2_4_weights() {
        let all = [
            (Factor::Login, 2),
            (Factor::Pii, 2),
            (Factor::Payments, 3),
            (Factor::FileUpload, 2),
            (Factor::UserContent, 2),
            (Factor::AdminArea, 2),
            (Factor::PublicApi, 1),
            (Factor::ThirdPartyScripts, 1),
            (Factor::MultiTenant, 3),
        ];
        for (factor, expected) in all {
            assert_eq!(weight(factor), expected, "{factor:?}");
        }
        let p = profile(&[], &all.map(|(f, _)| f), &Observed::default());
        assert_eq!(p.score, 18);
    }

    #[test]
    fn c2_5_tiers() {
        let none = BTreeSet::new();
        for (score, tier) in [
            (0, Tier::L1),
            (2, Tier::L1),
            (3, Tier::L2),
            (6, Tier::L2),
            (7, Tier::L3),
            (40, Tier::L3),
        ] {
            assert_eq!(tier_for(score, &none), tier, "score {score}");
        }
        for forced in [Factor::Payments, Factor::MultiTenant] {
            assert_eq!(
                tier_for(3, &BTreeSet::from([forced])),
                Tier::L3,
                "{forced:?}"
            );
            let p = profile(&[AppType::Static], &[forced], &Observed::default());
            assert_eq!(p.tier, Tier::L3, "declared {forced:?}");
        }
        let p = profile(&[AppType::Static], &[], &seen(&[Signal::MultiTenant], &[]));
        assert_eq!(
            (p.score, p.tier),
            (3, Tier::L3),
            "detected multi-tenant, undeclared"
        );
        let p = profile(
            &[AppType::Static],
            &[Factor::PublicApi, Factor::ThirdPartyScripts],
            &Observed::default(),
        );
        assert_eq!((p.score, p.tier), (2, Tier::L1));
    }

    #[test]
    fn c2_6_payment_hosts_force_l3_even_if_undeclared() {
        let p = profile(
            &[AppType::Static],
            &[],
            &seen(&[], &["checkout.razorpay.com", "cdn.example.com"]),
        );
        assert!(p.factors.contains(&Factor::Payments));
        assert!(p.app_types.contains(&AppType::Shop));
        assert_eq!(p.tier, Tier::L3);
        for host in [
            "stripe.com",
            "js.stripe.com",
            "WWW.PAYPAL.COM",
            "api.razorpay.com.",
            "pay.google.com",
        ] {
            assert!(is_payment_host(host), "{host}");
        }
        for host in [
            "notstripe.com",
            "stripe.com.evil.example",
            "google.com",
            "example.com",
        ] {
            assert!(!is_payment_host(host), "{host}");
        }
    }

    #[test]
    fn c2_7_tier_policy() {
        let l1 = TierPolicy::for_tier(Tier::L1);
        let l2 = TierPolicy::for_tier(Tier::L2);
        let l3 = TierPolicy::for_tier(Tier::L3);
        assert_eq!(
            [l1.fail_threshold, l2.fail_threshold, l3.fail_threshold],
            [Severity::Critical, Severity::High, Severity::Medium]
        );
        assert_eq!([l1.retries, l2.retries, l3.retries], [2, 1, 0]);
        assert_eq!(
            [
                l1.p0_negative_cases,
                l2.p0_negative_cases,
                l3.p0_negative_cases
            ],
            [0, 1, 2]
        );
        assert_eq!(
            [
                l1.p0_no_console_errors,
                l2.p0_no_console_errors,
                l3.p0_no_console_errors
            ],
            [false, false, true]
        );
    }
}
