;; Original Suss encoding-only composition template. Both empty nested
;; components must be replaced with exact compiled Source/Rust bytes, then
;; validated and executed; template parsing is not runtime evidence.
(component
 (type $factory (instance
  (export "marker" (type $marker (sub resource)))
  (type $own (own $marker))
  (export "[static]marker.make" (func async (param "value" u64) (param "ticket" u32) (result $own)))
  (export "[static]marker.relay" (func async (param "value" $own) (param "ticket" u32) (result $own)))
  (export "[static]marker.consume" (func async (param "value" $own) (param "ticket" u32) (result u64)))))
 (import "test:async-resource-statics/factory@1.0.0" (instance $provider (type $factory)))
 (component $source)
 (component $consumer)
 (instance $source (instantiate $source (with "test:async-resource-statics/factory@1.0.0" (instance $provider))))
 (export "source-view" (instance $source))
 (alias export $source "service" (instance $service))
 (alias export $source "mirror" (instance $mirror))
 (instance $left (instantiate $consumer (with "test:async-resource-statics/factory@1.0.0" (instance $service))))
 (instance $right (instantiate $consumer (with "test:async-resource-statics/factory@1.0.0" (instance $mirror))))
 (export "consumer-service" (instance $left))
 (export "consumer-mirror" (instance $right)))
