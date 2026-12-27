// Code between native_trampoline_start and native_trampoline_end is the only
// kernel code mapped while user code runs. Until enter_kernel has switched to
// the kernel's page tables, it may use only native_trampoline and its stack.
// Field offsets match TrapState in interrupts.rs.
.set KERNEL_ROOT, 0
.set USER_ROOT, 8
.set KERNEL_STACK, 16
.set ENTRY_STACK, 24
.set MASTER_ROOT, 32
.set CLEAR_BUFFERS, 40
.set DATA_SELECTOR, 42

.section .text.trampoline,"ax"
.balign 4096
.global native_trampoline_start
native_trampoline_start:
.macro save_registers
    push rax
    push rbx
    push rcx
    push rdx
    push rbp
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
.endm
.macro restore_registers_except_rax
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rbp
    pop rdx
    pop rcx
    pop rbx
.endm
// Copy the five words the processor pushed from the entry stack at rax + 8.
.macro copy_interrupt_frame
    push qword ptr [rax + 40]
    push qword ptr [rax + 32]
    push qword ptr [rax + 24]
    push qword ptr [rax + 16]
    push qword ptr [rax + 8]
.endm
// On a trap from user mode, switch to the kernel's page tables and move the
// frame to the thread's kernel stack. A trap from the kernel needs neither.
// error_code is 1 when a vector and an error code precede the frame.
.macro enter_kernel error_code
    test byte ptr [rsp + 8 + 16 * \error_code], 3
    jz 990f
    push rax
    mov rax, [rip + native_trampoline + KERNEL_ROOT]
    mov cr3, rax
    mov rax, rsp
    mov rsp, [rip + native_trampoline + KERNEL_STACK]
.if \error_code
    push qword ptr [rax + 56]
    push qword ptr [rax + 48]
.endif
    copy_interrupt_frame
    mov rax, [rax]
990:
    clear_user_access
    cld
.endm
.macro clear_user_access
    cmp byte ptr [rip + native_smap_enabled], 0
    je 991f
    clac
991:
.endm
.macro exception_no_error n
.global exception_\n
exception_\n:
    push 0
    push \n
    jmp exception_common
.endm
// These can arrive at any instruction, even between a page-table switch and
// iretq, so they use their own stack and never return.
.macro exception_fatal n
.global exception_\n
exception_\n:
.if \n != 8
    push 0
.endif
    push \n
    jmp fatal_common
.endm
.macro exception_error n
.global exception_\n
exception_\n:
    push \n
    jmp exception_common
.endm
exception_no_error 0
exception_no_error 1
exception_fatal 2
exception_no_error 3
exception_no_error 4
exception_no_error 5
exception_no_error 6
exception_no_error 7
exception_fatal 8
exception_no_error 9
exception_error 10
exception_error 11
exception_error 12
exception_error 13
.global exception_14
exception_14:
    push 14
    jmp page_fault_common
exception_no_error 15
exception_no_error 16
exception_error 17
exception_fatal 18
exception_no_error 19
exception_no_error 20
exception_error 21
exception_no_error 22
exception_no_error 23
exception_no_error 24
exception_no_error 25
exception_no_error 26
exception_no_error 27
exception_no_error 28
exception_error 29
exception_error 30
exception_no_error 31

exception_common:
    enter_kernel 1
    save_registers
    lea rdi, [rsp + 120]
    and rsp, -16
    call native_exception
    mov rsp, rax
    jmp restore_frame

fatal_common:
    save_registers
    mov rax, [rip + native_trampoline + MASTER_ROOT]
    mov cr3, rax
    clear_user_access
    cld
    lea rdi, [rsp + 120]
    and rsp, -16
    call native_fault
1:  cli
    hlt
    jmp 1b

// A page fault may be recovered only by the early memory-protection probes.
page_fault_common:
    enter_kernel 1
    save_registers
    lea rdi, [rsp + 120]
    call native_page_fault
    test rax, rax
    jz 2f
    mov rsp, rax
    jmp restore_frame
2:
    restore_registers_except_rax
    pop rax
    add rsp, 16 // discard the vector and error code
    push rax
    jmp return_from_trap

.global native_irq0
native_irq0:
    enter_kernel 0
    save_registers
    mov rdi, rsp
    call native_timer_interrupt
    mov rsp, rax
    jmp restore_frame

// Both PS/2 IRQs use the same saved-register layout as the timer.
.macro input_irq name, number
.global \name
\name:
    enter_kernel 0
    save_registers
    mov rdi, rsp
    mov esi, \number
    call native_input_interrupt
    mov rsp, rax
    jmp restore_frame
.endm
input_irq native_irq1, 1
input_irq native_irq12, 12

// IRQ 7 and 15 stay masked, so these vectors only report spurious interrupts.
.global native_irq7, native_irq15
native_irq15:
    push rax
    mov al, 0x20
    out 0x20, al // the primary controller did see its cascade line
    pop rax
native_irq7:
    iretq

restore_frame:
    restore_registers_except_rax
// The stack holds rax and an interrupt frame. Leave the kernel's page tables
// before returning to user mode.
return_from_trap:
    test byte ptr [rsp + 16], 3
    jz 1f
    mov rax, rsp
    mov rsp, [rip + native_trampoline + ENTRY_STACK]
    copy_interrupt_frame
    push qword ptr [rax]
    cmp byte ptr [rip + native_trampoline + CLEAR_BUFFERS], 0
    je 2f
    verw word ptr [rip + native_trampoline + DATA_SELECTOR]
2:  mov rax, [rip + native_trampoline + USER_ROOT]
    mov cr3, rax
1:  pop rax
    iretq

.global native_int80
native_int80:
    enter_kernel 0
    save_registers
    mov rdi, rsp
    call native_system_call
    mov rsp, rax
    jmp restore_frame
.balign 4096
.global native_trampoline_end
native_trampoline_end:

.section .text,"ax"
.global probe_write, probe_read, probe_execute
.global probe_write_resume, probe_read_resume, probe_execute_resume
probe_write:
    mov al, [rdi]
    mov [rdi], al
    xor eax, eax
    ret
probe_write_resume:
    mov eax, 1
    ret
probe_read:
    mov al, [rdi]
    xor eax, eax
    ret
probe_read_resume:
    mov eax, 1
    ret
probe_execute:
    xor eax, eax
    jmp rdi
probe_execute_resume:
    mov eax, 1
    ret

.section .data.rel.ro,"aw"
.global exception_vectors
.align 8
exception_vectors:
    .quad exception_0, exception_1, exception_2, exception_3
    .quad exception_4, exception_5, exception_6, exception_7
    .quad exception_8, exception_9, exception_10, exception_11
    .quad exception_12, exception_13, exception_14, exception_15
    .quad exception_16, exception_17, exception_18, exception_19
    .quad exception_20, exception_21, exception_22, exception_23
    .quad exception_24, exception_25, exception_26, exception_27
    .quad exception_28, exception_29, exception_30, exception_31
