.section .text,"ax"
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
.macro exception_error n
.global exception_\n
exception_\n:
    push \n
    jmp exception_common
.endm
exception_no_error 0
exception_no_error 1
exception_no_error 2
exception_no_error 3
exception_no_error 4
exception_no_error 5
exception_no_error 6
exception_no_error 7
exception_error 8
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
exception_no_error 18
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
    clear_user_access
    cld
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
    lea rdi, [rsp + 120]
    and rsp, -16
    call native_exception
    mov rsp, rax
    jmp restore_frame
1:  cli
    hlt
    jmp 1b

// A page fault may be recovered only by the early memory-protection probes.
page_fault_common:
    clear_user_access
    cld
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
    lea rdi, [rsp + 120]
    call native_page_fault
    test rax, rax
    jz 2f
    mov rsp, rax
    jmp restore_frame
2:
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
    pop rax
    add rsp, 16
    iretq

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

.global native_irq0
native_irq0:
    clear_user_access
    cld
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
    mov rdi, rsp
    call native_timer_interrupt
    mov rsp, rax
    jmp restore_frame

// Both PS/2 IRQs use the same saved-register layout as the timer.
.macro input_irq name, number
.global \name
\name:
    clear_user_access
    cld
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
    mov rdi, rsp
    mov esi, \number
    call native_input_interrupt
    mov rsp, rax
    jmp restore_frame
.endm
input_irq native_irq1, 1
input_irq native_irq12, 12
restore_frame:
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
    pop rax
    iretq

.global native_int80
native_int80:
    clear_user_access
    cld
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
    mov rdi, rsp
    call native_system_call
    mov rsp, rax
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
    pop rax
    iretq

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
