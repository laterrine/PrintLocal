/* Windows 32 bits (i686-pc-windows-gnu) : la std Rust attend l'enregistrement des tables DWARF de libgcc,
   absent du lien avec Zig. Le lecteur est compilé avec -C panic=abort et ne déroule jamais la pile :
   ces deux points d'entrée peuvent donc rester vides. */
void __register_frame_info(const void *begin, void *object) { (void)begin; (void)object; }
void *__deregister_frame_info(const void *begin) { (void)begin; return 0; }
