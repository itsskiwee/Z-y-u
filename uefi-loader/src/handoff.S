.section .text,"ax"
.code64
.global zi_uefi_handoff
zi_uefi_handoff:
    cli
    sub rsp, 16
    mov word ptr [rsp], 23
    lea rax, [rip + zi_gdt]
    mov qword ptr [rsp + 2], rax
    lgdt [rsp]
    add rsp, 16
    push 8
    lea rax, [rip + zi_compat]
    push rax
    retfq

.code32
zi_compat:
    mov esi, ecx
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov eax, cr0
    and eax, 0x7fffffff
    mov cr0, eax
    mov ecx, 0xc0000080
    rdmsr
    and eax, 0xfffffeff
    wrmsr
    mov eax, cr4
    and eax, 0xffffffdf
    mov cr4, eax
    cld
    mov edi, 0xc000
    mov ecx, 4096
    mov eax, 0xa5a5a5a5
    rep stosd
    mov esp, 0x10000
    sub esp, 4
    push 0
    push esi
    push 3
    mov eax, 0x1000
    call eax
    ud2

.p2align 3
zi_gdt:
    .quad 0
    .quad 0x00cf9a000000ffff
    .quad 0x00cf92000000ffff
.code64
