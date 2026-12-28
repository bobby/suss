//! Scoped roots for dynamic Wasmtime values. Since Wasmtime 52, calls and
//! heap reads return references valid only until the next GC heap change.
//! Root them in the caller's scope before another guest call or allocation.
use wasmtime::{AnyRef, ArrayRef, AsContextMut, Func, MaybeRooted, Result, Rooted, StructRef, Val};

pub trait RootedCall {
    fn call_rooted(
        &self,
        store: impl AsContextMut,
        args: &[Val],
        results: &mut [Val],
    ) -> Result<()>;
}

impl RootedCall for Func {
    fn call_rooted(
        &self,
        mut store: impl AsContextMut,
        args: &[Val],
        results: &mut [Val],
    ) -> Result<()> {
        self.call(&mut store, args, results)?;
        Val::ensure_all_rooted(store, results)
    }
}

pub trait RootedCast: Copy + Into<MaybeRooted<AnyRef>> {
    fn rooted_struct(&self, mut store: impl AsContextMut) -> Result<Option<Rooted<StructRef>>> {
        (*self)
            .into()
            .to_unrooted(&store)?
            .as_struct(&store)?
            .map(|r| r.to_rooted(&mut store))
            .transpose()
    }

    fn rooted_array(&self, mut store: impl AsContextMut) -> Result<Option<Rooted<ArrayRef>>> {
        (*self)
            .into()
            .to_unrooted(&store)?
            .as_array(&store)?
            .map(|r| r.to_rooted(&mut store))
            .transpose()
    }
}

impl RootedCast for MaybeRooted<AnyRef> {}
impl RootedCast for Rooted<AnyRef> {}

pub trait RootedFields {
    fn rooted_field(&self, store: impl AsContextMut, index: usize) -> Result<Val>;
    fn rooted_fields(&self, store: impl AsContextMut) -> Result<Vec<Val>>;
}

macro_rules! rooted_fields {
    ($ty:ty) => {
        impl RootedFields for $ty {
            fn rooted_field(&self, mut store: impl AsContextMut, index: usize) -> Result<Val> {
                self.field(&store, index)?.to_rooted(&mut store)
            }

            fn rooted_fields(&self, mut store: impl AsContextMut) -> Result<Vec<Val>> {
                let mut fields: Vec<_> = self.fields(store.as_context())?.collect();
                Val::ensure_all_rooted(store, &mut fields)?;
                Ok(fields)
            }
        }
    };
}
rooted_fields!(StructRef);
rooted_fields!(wasmtime::ExnRef);

pub trait RootedElements {
    fn rooted_get(&self, store: impl AsContextMut, index: u32) -> Result<Val>;
    fn rooted_elements(&self, store: impl AsContextMut) -> Result<Vec<Val>>;
}

impl RootedElements for ArrayRef {
    fn rooted_get(&self, mut store: impl AsContextMut, index: u32) -> Result<Val> {
        self.get(&store, index)?.to_rooted(&mut store)
    }

    fn rooted_elements(&self, mut store: impl AsContextMut) -> Result<Vec<Val>> {
        let mut elements: Vec<_> = self.elems(store.as_context())?.collect();
        Val::ensure_all_rooted(store, &mut elements)?;
        Ok(elements)
    }
}
