#[test]
fn base_operators_cover_logic_gates_mux_cmp_arith_and_pla_lut() {
    use pipeline_runtime::ontology::{arith, cmp, logic, lut, mux};

    // Full truth tables for all 2-input gates and 1-input NOT
    assert!(logic::not(false));
    assert!(!logic::not(true));
    for a in [false, true] {
        for b in [false, true] {
            assert_eq!(logic::and(a, b), a && b);
            assert_eq!(logic::or(a, b), a || b);
            assert_eq!(logic::nand(a, b), !(a && b));
            assert_eq!(logic::nor(a, b), !(a || b));
            assert_eq!(logic::xor(a, b), a ^ b);
            assert_eq!(logic::xnor(a, b), a == b);
            assert_eq!(logic::implies(a, b), !a || b);
        }
    }
    assert!(logic::and3(true, true, true));
    assert!(!logic::and3(true, false, true));
    assert!(logic::and4(true, true, true, true));
    assert!(!logic::and4(true, true, true, false));
    assert!(logic::or3(false, true, false));
    assert!(!logic::or3(false, false, false));
    assert!(logic::or4(false, false, false, true));
    assert!(!logic::or4(false, false, false, false));
    assert!(logic::all(&[true, true]));
    assert!(!logic::all(&[true, false]));
    assert!(logic::any(&[false, true]));
    assert!(logic::none(&[false, false]));

    let mut bus: logic::SignalBus<4> = logic::SignalBus::new();
    bus.set(0, true);
    bus.set(2, true);
    assert!(bus.get(0));
    assert!(!bus.get(1));
    assert_eq!(bus.to_u64(), 0b0101);
    assert!(bus.and_mask(0b0101));
    assert!(!bus.and_mask(0b0111));
    assert!(bus.or_mask(0b0011));
    assert!(!bus.or_mask(0b1010));

    // Multiplexers & gating
    assert_eq!(mux::mux2(true, 10, 20), 10);
    assert_eq!(mux::mux2(false, 10, 20), 20);
    assert_eq!(mux::mux2_lazy(true, 7, |x| x + 1, |_| panic!()), 8);
    assert_eq!(mux::mux4(false, false, 0, 1, 2, 3), 0);
    assert_eq!(mux::mux4(false, true, 0, 1, 2, 3), 1);
    assert_eq!(mux::mux4(true, false, 0, 1, 2, 3), 2);
    assert_eq!(mux::mux4(true, true, 0, 1, 2, 3), 3);
    assert_eq!(mux::mux_opt(Some(42), 99), 42);
    assert_eq!(mux::mux_opt(None, 99), 99);
    assert_eq!(mux::gate_opt(true, 42), Some(42));
    assert_eq!(mux::gate_opt(false, 42), None);
    assert_eq!(mux::priority_mux([(false, 1), (true, 2), (true, 3)], 9), 2);
    assert_eq!(mux::priority_mux([(false, 1), (false, 2)], 9), 9);

    // Comparators
    assert!(cmp::eq(5, 5));
    assert!(cmp::ne(5, 6));
    assert!(cmp::lt(4, 5));
    assert!(cmp::le(5, 5));
    assert!(cmp::gt(6, 5));
    assert!(cmp::ge(5, 5));
    assert!(cmp::in_range_incl(5, 1, 5));
    assert!(!cmp::in_range_half_open(5, 1, 5));
    assert!(cmp::in_range_half_open(4, 1, 5));
    assert!(cmp::elapsed_ge(3_000, 0, 3_000));
    assert!(!cmp::elapsed_ge(2_999, 0, 3_000));
    assert!(cmp::is_some(&Some(1)));
    assert!(cmp::is_none(&None::<u32>));

    // Arithmetic, EMA, latches, streak, and ladders
    assert_eq!(arith::clamp_u32(150, 10, 100), 100);
    assert_eq!(arith::clamp_u64(5, 10, 100), 10);
    assert_eq!(arith::min_u32(3, 9), 3);
    assert_eq!(arith::max_u32(3, 9), 9);
    assert_eq!(arith::min_u64(3, 9), 3);
    assert_eq!(arith::max_u64(3, 9), 9);
    assert_eq!(
        arith::scale_ratio_u32(4_000_000, 85, 100, 0, 500_000, 8_000_000),
        3_400_000
    );
    assert_eq!(
        arith::scale_ratio_u32(1_000_000, 105, 100, 50_000, 500_000, 2_000_000),
        1_100_000
    );
    assert_eq!(arith::ema_u64(None, 1000, 7, 8), 1000);
    assert_eq!(arith::ema_u64(Some(1000), 1800, 7, 8), 1100);
    assert_eq!(arith::streak_step(2, true, false), 3);
    assert_eq!(arith::streak_step(2, true, true), 0);
    assert_eq!(arith::streak_step(2, false, false), 2);
    assert_eq!(arith::latch_u64(None, 50, true), Some(50));
    assert_eq!(arith::latch_u64(Some(50), 99, true), Some(50));
    assert_eq!(arith::latch_u64(Some(50), 99, false), None);
    assert_eq!(arith::min_latch_u32(None, 400, true), Some(400));
    assert_eq!(arith::min_latch_u32(Some(400), 600, true), Some(400));
    assert_eq!(arith::min_latch_u32(Some(400), 300, true), Some(300));
    assert_eq!(arith::min_latch_u32(Some(400), 100, false), Some(400));

    let ladder = [5, 10, 20, 30, 60];
    assert_eq!(arith::ladder_step_up(&ladder, 20, 60), 30);
    assert_eq!(arith::ladder_step_up(&ladder, 20, 25), 20);
    assert_eq!(arith::ladder_step_down(&ladder, 60, 2, 10), 20);
    assert_eq!(arith::ladder_step_down(&ladder, 20, 3, 10), 10);

    // PLA truth-table lookups backed by appsdk-table-engine (fail-closed)
    let unique_rows = [(0u8, "zero"), (1u8, "one")];
    assert_eq!(
        lut::pla_unique(&unique_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Ok("one")
    );
    assert_eq!(
        lut::pla_unique(&unique_rows, |r| r.0 == 9, |r| Ok(r.1)),
        Err("TABLE_NO_MATCH")
    );
    let ambig_rows = [(1u8, "a"), (1u8, "b")];
    assert_eq!(
        lut::pla_unique(&ambig_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Err("TABLE_RULE_AMBIGUOUS")
    );
    assert_eq!(
        lut::pla_ordered(&ambig_rows, |r| r.0 == 1, |r| Ok(r.1)),
        Ok("a")
    );
    assert_eq!(
        lut::pla_ordered(&ambig_rows, |r| r.0 == 9, |r| Ok(r.1)),
        Err("TABLE_NO_MATCH")
    );
    assert_eq!(
        lut::lookup_unique(&unique_rows, |r| r.0 == 0),
        Ok(&(0u8, "zero"))
    );
    assert_eq!(
        lut::lookup_unique(&unique_rows, |r| r.0 == 9),
        Err("TABLE_NO_MATCH")
    );
    assert_eq!(
        lut::lookup_unique(&ambig_rows, |r| r.0 == 1),
        Err("TABLE_RULE_AMBIGUOUS")
    );

    // Crate-root re-exports and extended gates (nand3, nor3, enable, demux2, require, select_result)
    assert!(!pipeline_runtime::logic::nand3(true, true, true));
    assert!(pipeline_runtime::logic::nand3(true, false, true));
    assert!(pipeline_runtime::logic::nor3(false, false, false));
    assert!(!pipeline_runtime::logic::nor3(false, true, false));
    assert!(pipeline_runtime::logic::enable(true, true));
    assert!(!pipeline_runtime::logic::enable(false, true));
    assert_eq!(pipeline_runtime::mux::demux2(false, 7u8), (Some(7), None));
    assert_eq!(pipeline_runtime::mux::demux2(true, 7u8), (None, Some(7)));
    assert_eq!(pipeline_runtime::mux::require(true, "E"), Ok(()));
    assert_eq!(pipeline_runtime::mux::require(false, "E"), Err("E"));
    assert_eq!(pipeline_runtime::mux::select_result(true, 1u8, "E"), Ok(1));
    assert_eq!(
        pipeline_runtime::mux::select_result(false, 1u8, "E"),
        Err("E")
    );

    // Public catalog non-empty and unique per (category, name)
    let ops = pipeline_runtime::operators::BASE_OPERATORS;
    assert!(ops.len() >= 168);
    let mut seen = std::collections::BTreeSet::new();
    let mut cats = std::collections::BTreeSet::new();
    for spec in ops {
        assert!(
            seen.insert((spec.category, spec.name)),
            "duplicate operator spec: {:?}",
            spec
        );
        cats.insert(spec.category);
    }
    for required in [
        "logic",
        "mux",
        "cmp",
        "arith",
        "lut",
        "flag_lut",
        "fold",
        "timer",
        "ring_dedup",
        "geometry",
        "parse_gate",
        "graph",
    ] {
        assert!(cats.contains(required), "missing category {required}");
    }

    // 1. flag_lut (Tagged, FlagRow, FlagRowPolicy, decide_flag_row, port sizes <= 64B)
    {
        use pipeline_runtime::flag_lut::{
            decide_flag_row, FlagRow, FlagRowPolicy, Tagged, ANY, IS, NOT,
        };
        const { assert!(std::mem::size_of::<Tagged<[bool; 8], [u32; 8]>>() <= 64) };
        let rules = [
            FlagRow {
                when: [IS, NOT],
                out: 10u8,
            },
            FlagRow {
                when: [NOT, ANY],
                out: 20u8,
            },
        ];
        let policy = FlagRowPolicy { rules: &rules };
        assert_eq!(policy.decide([true, false]), Ok(10));
        assert_eq!(policy.decide([false, true]), Ok(20));
        assert_eq!(policy.decide([false, false]), Ok(20));
        assert_eq!(policy.decide([true, true]), Err("FLAG_ROW_NO_MATCH".into()));
        let tagged = decide_flag_row(
            &policy,
            Tagged {
                value: [true, false],
                payload: 99u32,
            },
        )
        .unwrap();
        assert_eq!(
            tagged,
            Tagged {
                value: 10,
                payload: 99
            }
        );
        let ambig = [
            FlagRow {
                when: [IS, ANY],
                out: 1u8,
            },
            FlagRow {
                when: [ANY, IS],
                out: 2u8,
            },
        ];
        assert_eq!(
            FlagRowPolicy { rules: &ambig }.decide([true, true]),
            Err("TABLE_RULE_AMBIGUOUS".into())
        );
    }

    // 2. fold (Max, Min, Sum, CountTrue, AnyTrue, AllTrue, empty batch)
    {
        use pipeline_runtime::fold::{
            fold_bools, fold_lanes, LaneFold, LaneFoldRule, LaneFoldTable, Lanes,
        };
        struct Folds<'a>(&'a [LaneFoldRule]);
        impl LaneFoldTable<6> for Folds<'_> {
            fn lane_fold_rows(&self) -> &[LaneFoldRule] {
                self.0
            }
        }
        struct Row([u32; 6]);
        impl Lanes<6> for Row {
            fn lanes(&self) -> [u32; 6] {
                self.0
            }
        }
        let rules = [
            LaneFoldRule {
                lane: 0,
                fold: LaneFold::Max,
            },
            LaneFoldRule {
                lane: 1,
                fold: LaneFold::Min,
            },
            LaneFoldRule {
                lane: 2,
                fold: LaneFold::Sum,
            },
            LaneFoldRule {
                lane: 3,
                fold: LaneFold::CountTrue,
            },
            LaneFoldRule {
                lane: 4,
                fold: LaneFold::AnyTrue,
            },
            LaneFoldRule {
                lane: 5,
                fold: LaneFold::AllTrue,
            },
        ];
        let cfg = Folds(&rules);
        assert_eq!(fold_lanes::<_, Row, 6>(&cfg, &[]), Ok(None));
        let batch = [
            Row([2, 8, 5, 1, 0, 1]),
            Row([9, 3, 7, 5, 1, 1]),
            Row([4, 6, 3, 0, 0, 0]),
        ];
        assert_eq!(fold_lanes(&cfg, &batch), Ok(Some([9, 3, 15, 2, 1, 0])));
        assert_eq!(fold_bools(&[false, true, true], LaneFold::CountTrue), 2);
        assert_eq!(fold_bools(&[false, false], LaneFold::AnyTrue), 0);
        assert_eq!(fold_bools(&[], LaneFold::AllTrue), 1);
    }

    // 3. timer (cooldown, retry_backoff_fold, heartbeat_timeout, debounce_latch, token_bucket)
    {
        use pipeline_runtime::timer::{
            cooldown_gate, debounce_latch, heartbeat_timeout_gate, retry_backoff_fold,
            token_bucket_step, RetryBackoffOut, RetryBackoffRow,
        };
        assert!(cooldown_gate(100, None, 50));
        assert!(!cooldown_gate(120, Some(100), 50));
        assert!(cooldown_gate(150, Some(100), 50));
        let bands = [
            RetryBackoffRow {
                min_attempt: 1,
                max_attempt: Some(3),
                action: "retry",
                base_delay_ms: 100,
                multiplier_num: 2,
                multiplier_den: 1,
                max_delay_ms: 350,
            },
            RetryBackoffRow {
                min_attempt: 4,
                max_attempt: None,
                action: "give_up",
                base_delay_ms: 0,
                multiplier_num: 1,
                multiplier_den: 1,
                max_delay_ms: 0,
            },
        ];
        assert_eq!(
            retry_backoff_fold(&bands, 1),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 100
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 2),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 200
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 3),
            Ok(RetryBackoffOut {
                action: "retry",
                delay_ms: 350
            })
        );
        assert_eq!(
            retry_backoff_fold(&bands, 5),
            Ok(RetryBackoffOut {
                action: "give_up",
                delay_ms: 0
            })
        );
        assert_eq!(retry_backoff_fold(&bands, 0), Err("RETRY_BACKOFF_NO_MATCH"));
        assert_eq!(heartbeat_timeout_gate(1_000, 900, 500, 2, 3), (false, 0));
        assert_eq!(heartbeat_timeout_gate(2_000, 900, 500, 2, 3), (true, 3));
        assert_eq!(debounce_latch(100, true, None, 200), (false, Some(100)));
        assert_eq!(debounce_latch(300, true, Some(100), 200), (true, Some(100)));
        assert_eq!(debounce_latch(350, false, Some(100), 200), (false, None));
        let ok_tb = token_bucket_step(10, 500, 20, 25, 15);
        assert!(ok_tb.allowed && ok_tb.next_tokens == 5 && ok_tb.deficit == 0);
        let deny_tb = token_bucket_step(2, 100, 10, 20, 10);
        assert!(!deny_tb.allowed && deny_tb.next_tokens == 3 && deny_tb.deficit == 7);
    }

    // 4. ring_dedup
    {
        use pipeline_runtime::ring_dedup::{
            idempotent_seen_check, ring_slot_next, watermark_hysteresis_gate,
        };
        let ring = [Some(10u32), None, Some(25u32)];
        assert!(idempotent_seen_check(&ring, &25));
        assert!(!idempotent_seen_check(&ring, &99));
        assert!(watermark_hysteresis_gate(false, 80, 30, 80));
        assert!(watermark_hysteresis_gate(true, 50, 30, 80));
        assert!(!watermark_hysteresis_gate(true, 30, 30, 80));
        assert!(!watermark_hysteresis_gate(false, 50, 30, 80));
        assert_eq!(ring_slot_next(2, 3), 0);
        assert_eq!(ring_slot_next(0, 0), 0);
    }

    // 5. geometry
    {
        use pipeline_runtime::geometry::{
            aspect_fit_rect, clamp_rect_inside, grid_pack_cells, norm_to_rect_px, RectI32,
        };
        let bounds = RectI32 {
            x: 100,
            y: 50,
            w: 800,
            h: 600,
        };
        assert_eq!(norm_to_rect_px(0, 10_000, bounds), (100, 649));
        assert_eq!(norm_to_rect_px(5_000, 5_000, bounds), (499, 349));
        assert_eq!(
            clamp_rect_inside(
                RectI32 {
                    x: 900,
                    y: 10,
                    w: 200,
                    h: 700
                },
                bounds
            ),
            RectI32 {
                x: 700,
                y: 50,
                w: 200,
                h: 600
            }
        );
        let cell = grid_pack_cells(5, 3, 320, 180, 10, 20);
        assert_eq!(
            (cell.col, cell.row, cell.rect.x, cell.rect.y),
            (2, 1, 650, 200)
        );
        let fit = aspect_fit_rect(
            1920,
            1080,
            RectI32 {
                x: 0,
                y: 0,
                w: 800,
                h: 600,
            },
        );
        assert_eq!(
            fit,
            RectI32 {
                x: 0,
                y: 75,
                w: 800,
                h: 450
            }
        );
    }
}
