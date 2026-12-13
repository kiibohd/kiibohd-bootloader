//! Polled SAM4S USB device port for the bootloader's single control endpoint.

use atsam4_hal::{
    clock::{Disabled, UdpClock, get_master_clock_frequency},
    gpio::{Pb10, Pb11, SysFn},
    pac::{PMC, UDP},
    udp::usb_device::{
        Result, UsbDirection, UsbError,
        bus::{PollResult, UsbBus},
        endpoint::{EndpointAddress, EndpointType},
    },
};
use cortex_m::{asm, interrupt::Mutex};

const TX_COMPLETE: u32 = 1 << 0;
const RX_OUT: u32 = 1 << 1;
const RX_SETUP: u32 = 1 << 2;
const STALL_SENT: u32 = 1 << 3;
const TX_READY: u32 = 1 << 4;
const FORCE_STALL: u32 = 1 << 5;
const RX_BANK_1: u32 = 1 << 6;
const DIRECTION_IN: u32 = 1 << 7;
const ENDPOINT_ENABLED: u32 = 1 << 15;
const STATUS_FLAGS: u32 = TX_COMPLETE | RX_OUT | RX_SETUP | STALL_SENT | RX_BANK_1;

pub struct ControlBus {
    udp: Mutex<UDP>,
    allocated: [bool; 2],
}

impl ControlBus {
    pub fn new(udp: UDP, _: UdpClock<Disabled>, _: Pb10<SysFn>, _: Pb11<SysFn>) -> Self {
        Self {
            udp: Mutex::new(udp),
            allocated: [false; 2],
        }
    }

    pub(crate) fn set_connected(&self, connected: bool) {
        self.access(|udp| {
            udp.txvc
                .write(|w| w.txvdis().clear_bit().puon().bit(connected))
        });
    }

    fn access<T>(&self, operation: impl FnOnce(&UDP) -> T) -> T {
        cortex_m::interrupt::free(|cs| operation(self.udp.borrow(cs)))
    }
}

// SAM4S UDP_CSR status flags preserve their values when written with one.
// Wait for software-controlled fields to cross into the USB clock domain.
fn update_csr(udp: &UDP, set: u32, clear: u32) {
    let csr = &udp.csr()[0];
    csr.modify(|r, w| unsafe { w.bits((r.bits() | STATUS_FLAGS | set) & !clear) });
    // TX_READY may be cleared by the controller before software observes it.
    let set = set & !TX_READY;
    while csr.read().bits() & (set | clear) != set {}
}

fn reset_endpoint(udp: &UDP) {
    udp.rst_ep.write(|w| w.ep0().set_bit());
    udp.rst_ep.write(|w| w.ep0().clear_bit());
    update_csr(udp, ENDPOINT_ENABLED, DIRECTION_IN | FORCE_STALL | TX_READY);
}

impl UsbBus for ControlBus {
    fn alloc_ep(
        &mut self,
        direction: UsbDirection,
        address: Option<EndpointAddress>,
        kind: EndpointType,
        size: u16,
        _: u8,
    ) -> Result<EndpointAddress> {
        let endpoint = EndpointAddress::from_parts(0, direction);
        let allocated = &mut self.allocated[usize::from(direction == UsbDirection::In)];
        if kind != EndpointType::Control || address.is_some_and(|address| address != endpoint) {
            return Err(UsbError::InvalidEndpoint);
        }
        if *allocated || size > 64 {
            return Err(UsbError::EndpointMemoryOverflow);
        }
        *allocated = true;
        Ok(endpoint)
    }

    fn enable(&mut self) {
        // ClockController configured PLLB and the UDP prescaler.
        let pmc = unsafe { &*PMC::ptr() };
        unsafe {
            pmc.pmc_pcer1.write_with_zero(|w| w.pid34().set_bit());
            pmc.pmc_scer.write_with_zero(|w| w.udp().set_bit());
        }
        self.access(|udp| udp.txvc.write(|w| w.txvdis().clear_bit().puon().set_bit()));
    }

    fn reset(&self) {
        self.access(|udp| {
            udp.glb_stat.reset();
            udp.faddr.write(|w| w.fen().set_bit());
            reset_endpoint(udp);
        });
    }

    fn set_device_address(&self, address: u8) {
        self.access(|udp| {
            udp.faddr
                .write(|w| unsafe { w.fen().set_bit().fadd().bits(address) });
            udp.glb_stat.write(|w| w.fadden().set_bit());
        });
    }

    fn write(&self, address: EndpointAddress, data: &[u8]) -> Result<usize> {
        if address != EndpointAddress::from_parts(0, UsbDirection::In) {
            return Err(UsbError::InvalidEndpoint);
        }
        if data.len() > 64 {
            return Err(UsbError::BufferOverflow);
        }
        self.access(|udp| {
            if udp.csr()[0].read().bits() & (TX_READY | RX_SETUP | RX_OUT) != 0 {
                return Err(UsbError::WouldBlock);
            }
            for &byte in data {
                unsafe { udp.fdr[0].write_with_zero(|w| w.fifo_data().bits(byte)) };
            }
            update_csr(udp, TX_READY, 0);
            Ok(data.len())
        })
    }

    fn read(&self, address: EndpointAddress, data: &mut [u8]) -> Result<usize> {
        if address != EndpointAddress::from_parts(0, UsbDirection::Out) {
            return Err(UsbError::InvalidEndpoint);
        }
        self.access(|udp| {
            let csr = udp.csr()[0].read();
            let setup = csr.bits() & RX_SETUP != 0;
            let received = if setup { RX_SETUP } else { RX_OUT };
            if csr.bits() & received == 0 {
                return Err(UsbError::WouldBlock);
            }
            let count = usize::from(csr.rxbytecnt().bits());
            if count > data.len() || (setup && count != 8) {
                update_csr(udp, 0, received);
                return Err(UsbError::BufferOverflow);
            }
            for byte in &mut data[..count] {
                *byte = udp.fdr[0].read().fifo_data().bits();
            }
            if setup {
                // DIR must be set and synchronized before acknowledging SETUP.
                if data[0] & 0x80 != 0 {
                    update_csr(udp, DIRECTION_IN, FORCE_STALL | TX_COMPLETE);
                } else {
                    update_csr(udp, 0, DIRECTION_IN | FORCE_STALL | TX_COMPLETE);
                }
            }
            update_csr(udp, 0, received);
            Ok(count)
        })
    }

    fn set_stalled(&self, address: EndpointAddress, stalled: bool) {
        if address.index() == 0 {
            self.access(|udp| {
                if stalled {
                    update_csr(udp, FORCE_STALL, 0);
                } else {
                    update_csr(udp, 0, FORCE_STALL | STALL_SENT);
                }
            });
        }
    }

    fn is_stalled(&self, address: EndpointAddress) -> bool {
        address.index() == 0 && self.access(|udp| udp.csr()[0].read().bits() & FORCE_STALL != 0)
    }

    // The bootloader polls continuously and leaves the peripheral clocks on.
    fn suspend(&self) {}
    fn resume(&self) {}

    fn poll(&self) -> PollResult {
        self.access(|udp| {
            let isr = udp.isr.read();
            if isr.endbusres().bit() {
                unsafe { udp.icr.write_with_zero(|w| w.endbusres().set_bit()) };
                return PollResult::Reset;
            }
            let csr = udp.csr()[0].read().bits();
            if csr & STALL_SENT != 0 {
                update_csr(udp, 0, STALL_SENT);
            }
            let (ep_setup, ep_in_complete, ep_out) = if csr & RX_SETUP != 0 {
                (1, 0, 0)
            } else if csr & TX_COMPLETE != 0 {
                update_csr(udp, 0, TX_COMPLETE);
                (0, 1, 0)
            } else if csr & RX_OUT != 0 {
                (0, 0, 1)
            } else if isr.rxrsm().bit() || isr.wakeup().bit() || isr.extrsm().bit() {
                unsafe {
                    udp.icr.write_with_zero(|w| {
                        w.rxrsm().set_bit().wakeup().set_bit().extrsm().set_bit()
                    })
                };
                return PollResult::Resume;
            } else if isr.rxsusp().bit() {
                unsafe { udp.icr.write_with_zero(|w| w.rxsusp().set_bit()) };
                return PollResult::Suspend;
            } else {
                return PollResult::None;
            };
            PollResult::Data {
                ep_setup,
                ep_in_complete,
                ep_out,
            }
        })
    }

    fn force_reset(&self) -> Result<()> {
        self.set_connected(false);
        asm::delay((get_master_clock_frequency() / 1000).raw());
        self.set_connected(true);
        Ok(())
    }
}
