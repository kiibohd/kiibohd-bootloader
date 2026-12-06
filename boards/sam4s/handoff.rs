use core::arch::naked_asm;

use kiibohd_bootloader::BootVectors;

/// Transfer control to authenticated vectors. The callback is for the
/// diagnostic fixture only. A normal reset handler ignores its first argument.
///
/// # Safety
/// The application vector table and reset code must already be authenticated,
/// mapped at the supplied base, and safe to execute. The caller must stop
/// peripherals that could continue operating after the handoff.
#[allow(dead_code)]
pub unsafe fn jump(
    vector_base: u32,
    vectors: BootVectors,
    callback: extern "C" fn(u32, u32) -> !,
) -> ! {
    unsafe {
        branch(
            vectors.stack_pointer,
            vectors.reset_handler,
            vector_base,
            callback as usize,
        )
    }
}

/// Boot a verified application with reset-state interrupt masking and no callback.
#[allow(dead_code)]
pub unsafe fn boot(vector_base: u32, vectors: BootVectors) -> ! {
    unsafe { branch(vectors.stack_pointer, vectors.reset_handler, vector_base, 0) }
}

#[unsafe(naked)]
unsafe extern "C" fn branch(_stack: u32, _entry: u32, _vector_base: u32, _callback: usize) -> ! {
    naked_asm!(
        "cpsid i",
        "ldr r12, =0xe000e010", // SysTick CSR
        "mov r4, r0",
        "mov r5, r1",
        "movs r0, #0",
        "str r0, [r12]",
        "ldr r12, =0xe000ed04", // SCB ICSR
        "ldr r1, =0x0a000000",  // PendSV and SysTick clear
        "str r1, [r12]",
        "ldr r12, =0xe000e180", // NVIC ICER
        "movs r1, #0",
        "mvns r1, r1",
        "str r1, [r12]",
        "str r1, [r12, #4]",
        "ldr r12, =0xe000e280", // NVIC ICPR
        "str r1, [r12]",
        "str r1, [r12, #4]",
        "ldr r12, =0xe000ed08", // SCB VTOR
        "str r2, [r12]",
        "msr CONTROL, r0",
        "msr BASEPRI, r0",
        "dsb",
        "isb",
        "msr MSP, r4",
        "mov r0, r3",
        "cpsie i",
        "bx r5",
    )
}
