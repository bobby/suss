# Independent Rust local-resource caller: actual locked build

Actual build/componentization PASS in22.552seconds/6,209unchangedinputs/HEAD251c2e64 plus recorded own-test/SDK inputs. Pinned wit-bindgen0.61.1 builds the consumer with its locked34package resolution,then the repository standard locked wit-component tool validates/componentizes it. Consumer component283,865bytes;core281,335bytes. All8fixture source hashes and exact tool source match initial inputs; core/component bytes and manifest are retained.

The consumer imports a Source service with real local constructors,getters,async borrowed receiver/static calls and recursive data. There is NO Rust resource provider or Rust Box standing in for Source backing. This command executes ZERO program runtime cases and establishes no Source-local lifetime/interop/default acceptance. Those require the separately composed actual Source/consumer runtime control. Run python3 verify-sdk-build.py.
