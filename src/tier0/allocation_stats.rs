//! Diagnostic requested length/capacity, separate from allocator/RSS accounting.
#[derive(Default, Debug)]
pub(super) struct Bytes { length: usize, capacity: usize }
impl Bytes {
    fn add<T>(&mut self, data: &Vec<T>) {
        self.length += data.len() * std::mem::size_of::<T>();
        self.capacity += data.capacity() * std::mem::size_of::<T>();
    }
}
#[derive(Default, Debug)]
pub(super) struct Bodies {
    count: usize,
    records: usize,
    code: Bytes,
    operands: Bytes,
    names: Bytes,
    strings: Bytes,
    layouts: Bytes,
    sites: Bytes,
}
impl Bodies {
    pub(super) fn add(&mut self, b: &super::Body) {
        self.count += 1;
        self.records += std::mem::size_of::<super::Body>();
        self.code.add(&b.code);
        self.operands.add(&b.fixups);
        self.operands.add(&b.string_fixups);
        self.operands.add(&b.layout_fixups);
        self.operands.add(&b.jumps);
        self.operands.add(&b.context_ops);
        self.operands.add(&b.private_fixups);
        self.names.add(&b.names.words);
        self.names.add(&b.names.heap);
        for name in b.names.heap.iter().filter(|name| name.is_heap_allocated()) {
            self.names.length += name.len(); self.names.capacity += name.capacity();
        }
        for (_, name) in &b.private_fixups {
            self.operands.length += name.len(); self.operands.capacity += name.capacity();
        }
        self.strings.add(&b.strings);
        for text in &b.strings { self.strings.add(text); }
        self.layouts.add(&b.layouts);
        self.layouts.add(&b.scope_keys);
        self.layouts.add(&b.binding_flags);
        self.layouts.add(&b.release);
        for layout in &b.layouts { self.layouts.add(&layout.bindings); }
        self.sites.add(&b.creations);
        for creation in &b.creations { self.sites.add(&creation.environments); }
        self.sites.add(&b.islands);
        for island in &b.islands { self.sites.add(&island.3); }
        self.sites.add(&b.regexps);
        for regexp in &b.regexps { self.sites.add(&regexp.pattern); self.sites.add(&regexp.flags); }
        self.sites.add(&b.templates);
        for template in &b.templates {
            self.sites.add(&template.quasis);
            for (raw, cooked) in &template.quasis {
                self.sites.add(raw);
                if let Some(cooked) = cooked { self.sites.add(cooked); }
            }
        }
        self.sites.add(&b.class_sources);
        self.sites.add(&b.patterns);
    }
}
