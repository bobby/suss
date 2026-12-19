//! Rust host invoking the compiled Suss flagship pricing WIT component
//! across both synchronous and asynchronous exports.
use wasmtime::{
    Collector, Config, Engine as WasmEngine, Store,
    component::{Component, Linker},
};

mod bindings {
    wasmtime::component::bindgen!({
        path: "../pricing/api.wit",
        world: "engine",
        exports: {
            "suss:flagship/pricing.quote-order-async": async,
        },
    });
}

use bindings::Engine as PricingWorld;
use bindings::exports::suss::flagship::pricing::{
    DiscountTier, LineItem, PricingError, QuoteRequest,
};

fn make_engine() -> wasmtime::Result<WasmEngine> {
    let mut config = Config::new();
    config.wasm_gc(true);
    config.wasm_function_references(true);
    config.wasm_tail_call(true);
    config.wasm_exceptions(true);
    config.wasm_component_model(true);
    config.wasm_component_model_async(true);
    config.wasm_component_model_more_async_builtins(true);
    config.collector(Collector::Copying);
    config.gc_heap_initial_size(64 * 1024 * 1024);
    WasmEngine::new(&config)
}

fn sample_request() -> QuoteRequest {
    QuoteRequest {
        items: vec![
            LineItem {
                sku: "WIDGET-A".into(),
                unit_price: "19.99".into(),
                quantity: 3,
            },
            LineItem {
                sku: "CABLE-B".into(),
                unit_price: "0.10".into(),
                quantity: 2,
            },
        ],
        tier: DiscountTier::Percent(10),
        coupon: Some("WELCOME5".into()),
        tax_rate: "0.08".into(),
    }
}

fn main() -> wasmtime::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut sync_only = false;
    let mut component_path = None;
    for arg in args.by_ref() {
        if arg == "--sync-only" {
            sync_only = true;
        } else if component_path.is_none() {
            component_path = Some(arg);
        } else {
            return Err(wasmtime::Error::msg(format!("unexpected argument: {arg}")));
        }
    }
    let component_path = component_path.ok_or_else(|| {
        wasmtime::Error::msg("usage: suss-flagship-host [--sync-only] PRICING.wasm")
    })?;

    let engine = make_engine()?;
    let component = Component::from_file(&engine, &component_path)?;
    let linker = Linker::<()>::new(&engine);

    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    rt.block_on(async {
        let mut store = Store::new(&engine, ());
        let bindings = PricingWorld::instantiate_async(&mut store, &component, &linker).await?;
        let pricing = bindings.suss_flagship_pricing();

        // 1. Synchronous call with exact BigDecimal arithmetic, percent tier + coupon.
        let req = sample_request();
        let quote = pricing
            .call_quote_order(&mut store, &req)?
            .map_err(|e| wasmtime::Error::msg(format!("unexpected sync error: {e:?}")))?;
        println!(
            "sync quote: subtotal={} discount={} tax={} total={} items={} coupon={:?}",
            quote.subtotal,
            quote.discount,
            quote.tax,
            quote.total,
            quote.item_count,
            quote.applied_coupon
        );
        // 3 * 19.99 + 2 * 0.10 = 59.97 + 0.20 = 60.17
        // 10% tier (6.017) + WELCOME5 (5.00) = 11.017 -> 11.02
        // taxable = 60.17 - 11.02 = 49.15, tax @ 8% = 3.932 -> 3.93, total = 49.15 + 3.93 = 53.08
        assert_eq!(quote.subtotal, "60.17");
        assert_eq!(quote.discount, "11.02");
        assert_eq!(quote.tax, "3.93");
        assert_eq!(quote.total, "53.08");
        assert_eq!(quote.item_count, 5);
        assert_eq!(quote.applied_coupon.as_deref(), Some("WELCOME5"));

        // 2. Asynchronous call via canonical Component Model async (unoptimized async route).
        if !sync_only {
            let async_quote = store
                .run_concurrent(async |accessor| {
                    pricing.call_quote_order_async(accessor, req.clone()).await
                })
                .await??
                .map_err(|e| wasmtime::Error::msg(format!("unexpected async error: {e:?}")))?;
            println!(
                "async quote: subtotal={} discount={} tax={} total={} items={} coupon={:?}",
                async_quote.subtotal,
                async_quote.discount,
                async_quote.tax,
                async_quote.total,
                async_quote.item_count,
                async_quote.applied_coupon
            );
            assert_eq!(async_quote.total, quote.total);
            assert_eq!(async_quote.subtotal, quote.subtotal);
        }

        // 3. Flat discount with no coupon (WIT option::none -> Suss nil).
        let flat_req = QuoteRequest {
            items: vec![LineItem {
                sku: "PEN".into(),
                unit_price: "0.10".into(),
                quantity: 3,
            }],
            tier: DiscountTier::Flat("0.05".into()),
            coupon: None,
            tax_rate: "0.10".into(),
        };
        let flat_quote = pricing
            .call_quote_order(&mut store, &flat_req)?
            .map_err(|e| wasmtime::Error::msg(format!("unexpected flat error: {e:?}")))?;
        println!(
            "flat quote: subtotal={} discount={} tax={} total={} coupon={:?}",
            flat_quote.subtotal,
            flat_quote.discount,
            flat_quote.tax,
            flat_quote.total,
            flat_quote.applied_coupon
        );
        assert_eq!(flat_quote.subtotal, "0.30");
        assert_eq!(flat_quote.discount, "0.05");
        assert_eq!(flat_quote.tax, "0.03");
        assert_eq!(flat_quote.total, "0.28");
        assert_eq!(flat_quote.applied_coupon, None);

        // 4. Typed WIT error variants: empty order and unknown coupon.
        let empty_err = pricing
            .call_quote_order(
                &mut store,
                &QuoteRequest {
                    items: vec![],
                    tier: DiscountTier::None,
                    coupon: None,
                    tax_rate: "0.08".into(),
                },
            )?
            .expect_err("empty order should fail");
        assert!(matches!(empty_err, PricingError::EmptyOrder));
        println!("empty order error: {empty_err:?}");

        let coupon_err = pricing
            .call_quote_order(
                &mut store,
                &QuoteRequest {
                    coupon: Some("BOGUS".into()),
                    ..req.clone()
                },
            )?
            .expect_err("unknown coupon should fail");
        assert!(matches!(coupon_err, PricingError::UnknownCoupon(ref s) if s == "BOGUS"));
        println!("unknown coupon error: {coupon_err:?}");

        let invalid_err = pricing
            .call_quote_order(
                &mut store,
                &QuoteRequest {
                    tier: DiscountTier::Percent(101),
                    ..req
                },
            )?
            .expect_err("percent > 100 should fail");
        assert!(matches!(invalid_err, PricingError::InvalidAmount(ref s) if s == "101%"));
        println!("invalid amount error: {invalid_err:?}");

        Ok(())
    })
}
