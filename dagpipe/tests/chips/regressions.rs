use pipeline_runtime::ontology::*;

#[test]
fn operator_edge_case_regressions_are_overflow_and_boundary_safe() {
    use pipeline_runtime::{arith, budget, fold, geometry, parse_gate, ring_dedup, timer};

    // Inverted clamp bounds collapse to lo instead of panicking.
    assert_eq!(arith::clamp_u32(5, 10, 3), 10);
    assert_eq!(arith::clamp_u64(5, 10, 3), 10);

    // Widened ratio/EMA arithmetic must not lose precision to intermediate saturation.
    assert_eq!(
        arith::scale_ratio_u32(u32::MAX, u64::MAX, u64::MAX, 0, 0, 4_000_000_000),
        4_000_000_000
    );
    assert_eq!(arith::ema_u64(Some(u64::MAX), 0, 2, 2), u64::MAX);
    assert_eq!(arith::ema_u64(Some(u64::MAX), 0, 3, 2), u64::MAX);

    // Zero page limit never claims more pages with the same offset.
    let zero = fold::paginate_slice(&[1, 2, 3], 1, 0);
    assert_eq!(zero.items, &[] as &[i32]);
    assert_eq!(zero.offset, 1);
    assert!(!zero.has_more);
    assert_eq!(zero.next_offset, None);

    // Backoff uses widened stepping, preserves early max clamping, and stops on no progress.
    let frac = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 1_000,
        multiplier_num: 1,
        multiplier_den: 2,
        max_delay_ms: 350,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&frac, 2),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 350
        })
    );
    let wide = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 10_000_000_000_000_000_000,
        multiplier_num: 2,
        multiplier_den: 2,
        max_delay_ms: u64::MAX,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&wide, 1),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 10_000_000_000_000_000_000
        })
    );
    let steady = [timer::RetryBackoffRow {
        min_attempt: 0,
        max_attempt: None,
        action: "retry",
        base_delay_ms: 5,
        multiplier_num: 1,
        multiplier_den: 1,
        max_delay_ms: 100,
    }];
    assert_eq!(
        timer::retry_backoff_fold(&steady, 1_000_000),
        Ok(timer::RetryBackoffOut {
            action: "retry",
            delay_ms: 5
        })
    );

    // Token refill multiplies in u128 before dividing and only then saturates.
    let refill = timer::token_bucket_step(
        0,
        10_000_000_000_000_000_000,
        2,
        u64::MAX,
        20_000_000_000_000_000,
    );
    assert!(refill.allowed);
    assert_eq!(refill.next_tokens, 0);
    let refill_sat = timer::token_bucket_step(0, u64::MAX, u64::MAX, u64::MAX, u64::MAX);
    assert!(refill_sat.allowed);
    assert_eq!(refill_sat.next_tokens, 0);

    // Ring cursor wraps without adding one to usize::MAX.
    assert_eq!(ring_dedup::ring_slot_next(usize::MAX, 3), 1);
    assert_eq!(ring_dedup::ring_slot_next(usize::MAX, usize::MAX), 1);

    // Geometry saturates coordinates instead of truncating u32/u64 into i32.
    assert_eq!(
        geometry::clamp_rect_inside(
            geometry::RectI32 {
                x: 1_000_000,
                y: 0,
                w: 10,
                h: 10
            },
            geometry::RectI32 {
                x: 0,
                y: 0,
                w: u32::MAX,
                h: u32::MAX
            }
        ),
        geometry::RectI32 {
            x: 1_000_000,
            y: 0,
            w: 10,
            h: 10
        }
    );
    assert_eq!(
        geometry::norm_to_rect_px(
            10_000,
            10_000,
            geometry::RectI32 {
                x: -10,
                y: -10,
                w: u32::MAX,
                h: u32::MAX
            }
        ),
        (i32::MAX, i32::MAX)
    );
    let cell = geometry::grid_pack_cells(5, 3, u32::MAX, u32::MAX, 0, 0);
    assert_eq!(
        (cell.col, cell.row, cell.rect.x, cell.rect.y),
        (2, 1, i32::MAX, i32::MAX)
    );

    // URL host rejects invalid bare/bracketed ports instead of returning a partial host.
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:abc/path"),
        None
    );
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:0/path"),
        None
    );
    assert_eq!(
        parse_gate::extract_url_host("http://example.com:70000/path"),
        None
    );
    assert_eq!(parse_gate::extract_url_host("example.com:"), None);
    assert_eq!(parse_gate::extract_url_host("http://[::1]:70000/"), None);
    assert_eq!(
        parse_gate::extract_url_host("http://[::1]:65535/"),
        Some("::1".into())
    );

    // Pixel-only budget must not clamp to 1 when max_dimension == 0.
    assert_eq!(budget::fit_pixel_budget(100, 50, 1_250, 0), (50, 25));
    assert_eq!(budget::fit_pixel_budget(100, 50, 500, 20), (20, 10));

    // heartbeat_timeout_gate clamps max_misses == 0 to 1 so healthy heartbeats never time out.
    assert_eq!(
        timer::heartbeat_timeout_gate(1_000, 900, 500, 0, 0),
        (false, 0)
    );
    assert_eq!(
        timer::heartbeat_timeout_gate(2_000, 900, 500, 0, 0),
        (true, 1)
    );
}

#[test]
fn operator_second_pass_boundary_regressions_are_strict_and_budget_safe() {
    // The 1px floor must never let output pixels exceed max_pixels.
    assert_eq!(budget::fit_pixel_budget(1, 4, 1, 0), (1, 1));
    assert_eq!(budget::fit_pixel_budget(1, 100, 10, 0), (1, 10));
    assert_eq!(budget::fit_pixel_budget(100, 1, 10, 0), (10, 1));
    assert_eq!(budget::fit_pixel_budget(1, 5, 2, 0), (1, 2));
    assert_eq!(budget::fit_pixel_budget(100, 50, 500, 20), (20, 10));

    // Image extension normalization strips exactly one leading dot.
    assert_eq!(parse_gate::image_mime_for_ext(".PNG"), Some("image/png"));
    assert_eq!(parse_gate::image_mime_for_ext(" jpg "), Some("image/jpeg"));
    assert_eq!(parse_gate::image_mime_for_ext("..png"), None);
    assert_eq!(parse_gate::image_mime_for_ext("...jpg"), None);

    // Decimal parser rejects signs and only accepts ASCII digits after trim.
    assert_eq!(
        parse_gate::parse_bounded_u64("+42", 0, 100),
        Err("PARSE_INT_INVALID")
    );
    assert_eq!(parse_gate::parse_bounded_u64("0042", 0, 100), Ok(42));

    // SemVer suffix markers must be non-empty and build must not contain a second '+'.
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3+"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3-"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.3+a+b"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("v1.2.3-rc1+build.9"),
        Ok((1, 2, 3))
    );

    // URL host extraction rejects residual brackets instead of returning a malformed host.
    assert_eq!(parse_gate::extract_url_host("http://foo[bar]/"), None);
    assert_eq!(parse_gate::extract_url_host("http://[[::1]"), None);
    assert_eq!(
        parse_gate::extract_url_host("http://[::1]:8080/"),
        Some("::1".into())
    );
}

#[test]
fn operator_third_pass_overflow_and_tie_break_regressions() {
    // Quota addition overflow must fail closed instead of saturating into an allowed value.
    let quota = timer::fixed_window_quota_step(10, 0, 1_000, u64::MAX - 5, u64::MAX, 10);
    assert!(!quota.allowed);
    assert_eq!(quota.next_count, u64::MAX - 5);
    assert_eq!(quota.remaining, 5);

    // Top-K numeric ties treat -0.0 and 0.0 as equal and prefer the smaller index.
    let scores = [-0.0, 0.0, -1.0];
    assert_eq!(fold::topk_indices_by(&scores, 2, |x| *x), vec![0, 1]);

    // Pixel budget compares exact u64 pixel counts even beyond f64 integer precision.
    let side = u32::MAX;
    let pixels = u64::from(side) * u64::from(side);
    let (w, h) = budget::fit_pixel_budget(side, side, pixels - 1, 0);
    assert!(u64::from(w) * u64::from(h) <= pixels - 1);
    assert_eq!(budget::fit_pixel_budget(side, side, 1, 0), (1, 1));

    // ema_u64 saturates its u128 numerator without overflowing before the final clamp.
    assert_eq!(arith::ema_u64(Some(u64::MAX), 100, u64::MAX, 1), u64::MAX);

    // split_host_port rejects nested or malformed brackets.
    assert_eq!(parse_gate::split_host_port("[[::1]]"), None);
    assert_eq!(
        parse_gate::split_host_port("[::1]:443"),
        Some(("[::1]", Some(443)))
    );
}

#[test]
fn operator_fourth_pass_circuit_and_url_scheme_boundaries() {
    // Malformed Open state without opened_at_ms must fail closed instead of directly allowing.
    let cfg = timer::CircuitBreakerConfig {
        failure_threshold: 1,
        success_threshold: 1,
        open_timeout_ms: 100,
    };
    let malformed_open = timer::CircuitBreakerState {
        phase: timer::CircuitState::Open,
        failure_streak: 1,
        success_streak: 0,
        opened_at_ms: None,
    };
    let out = timer::circuit_breaker_step(
        malformed_open,
        cfg,
        timer::CircuitBreakerEvent::Tick,
        1_000_000,
    );
    assert!(!out.allowed);
    assert_eq!(out.state.phase, timer::CircuitState::Open);

    // URL host extraction only recognizes a valid leading scheme; query URLs stay in the authority.
    assert_eq!(
        parse_gate::extract_url_host("example.com/redirect?next=http://evil.example/"),
        Some("example.com".into())
    );
    assert_eq!(
        parse_gate::extract_url_host("user@example.com?next=://x"),
        Some("example.com".into())
    );
    assert_eq!(parse_gate::extract_url_host("://example.com"), None);
    assert_eq!(
        parse_gate::extract_url_host("HTTPS://Example.COM:443/path"),
        Some("example.com".into())
    );
}

#[test]
fn parse_gate_render_template_single_pass_boundaries() {
    assert_eq!(
        parse_gate::render_template(
            "hello {name}: {body}",
            &[("name", "world"), ("body", "{name} literal")]
        ),
        Ok("hello world: {name} literal".to_string())
    );
    assert_eq!(
        parse_gate::render_template("literal {unknown} and {open", &[("name", "x")]),
        Ok("literal {unknown} and {open".to_string())
    );
    assert_eq!(
        parse_gate::render_template("{a} {a}", &[("a", "1")]),
        Ok("1 1".to_string())
    );
    assert_eq!(
        parse_gate::render_template("{a}", &[("a", "1"), ("a", "2")]),
        Err("PARSE_TEMPLATE_DUPLICATE_KEY")
    );
}

#[test]
fn operator_fifth_pass_range_containment_and_semver_leading_zeroes() {
    // Chunks crossing the expected start boundary must not count as exact coverage.
    assert_eq!(
        range::assemble_contiguous(&[range::RangeU32::new(0, 5)], range::RangeU32::new(2, 5)),
        Err("RANGE_GAP")
    );
    assert_eq!(
        range::assemble_contiguous(
            &[
                range::RangeU32::new(0, 3),
                range::RangeU32::new(2, 4),
                range::RangeU32::new(4, 5)
            ],
            range::RangeU32::new(2, 5)
        ),
        Ok(range::RangeU32::new(2, 5))
    );

    // Strict SemVer core rejects leading zeroes in numeric components.
    assert_eq!(
        parse_gate::parse_semver_core("01.2.3"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.02.3"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(
        parse_gate::parse_semver_core("1.2.03"),
        Err("PARSE_SEMVER_INVALID")
    );
    assert_eq!(parse_gate::parse_semver_core("0.0.0"), Ok((0, 0, 0)));
}

#[test]
fn lut_fail_closed_key_queries_and_upgraded_table_engine_queries() {
    use pipeline_runtime::lut;

    let pairs = [("openai", "openai_chat"), ("responses", "responses")];
    assert_eq!(lut::contains_key(&pairs, &"openai"), Ok(true));
    assert_eq!(lut::contains_key(&pairs, &"missing"), Ok(false));
    assert_eq!(
        lut::lookup_value(&pairs, &"openai"),
        Ok(Some("openai_chat"))
    );
    assert_eq!(lut::lookup_value(&pairs, &"missing"), Ok(None));
    assert_eq!(lut::lookup_key(&pairs, &"openai_chat"), Ok(Some(&"openai")));
    assert_eq!(lut::lookup_key(&pairs, &"unknown"), Ok(None));

    let dup_keys = [("openai", "a"), ("openai", "b")];
    assert_eq!(
        lut::contains_key(&dup_keys, &"openai"),
        Err("TABLE_RULE_AMBIGUOUS")
    );
    assert_eq!(
        lut::lookup_value(&dup_keys, &"openai"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    let dup_targets = [("a", "same"), ("b", "same")];
    assert_eq!(
        lut::lookup_key(&dup_targets, &"same"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    let flags = [("on", true), ("off", false)];
    assert_eq!(lut::enabled_key(&flags, &"on"), Ok(true));
    assert_eq!(lut::enabled_key(&flags, &"off"), Ok(false));
    assert_eq!(lut::enabled_key(&flags, &"missing"), Ok(false));

    let conflicting_flags = [("x", true), ("x", false)];
    assert_eq!(
        lut::enabled_key(&conflicting_flags, &"x"),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    // Smoke test upgraded appsdk-table-engine rev c1a255e95 query helpers.
    assert!(table_engine::contains_key(&flags, "on"));
    assert!(table_engine::contains_key_opt(&flags, Some("off")));
    assert!(!table_engine::contains_key_opt(&flags, None));
    assert!(table_engine::enabled_key(&flags, "on"));
    assert!(!table_engine::enabled_key(&flags, "off"));
    assert_eq!(
        table_engine::lookup_value(&pairs, "openai"),
        Some("openai_chat")
    );
    assert_eq!(
        table_engine::lookup_value_or(&pairs, "missing", "fallback"),
        "fallback"
    );
    assert_eq!(
        table_engine::lookup_key(&pairs, "openai_chat"),
        Some("openai")
    );
}
