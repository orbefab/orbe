; A sketch drives a 74HC595 by toggling port pins: PB5 is SRCLK, the pin Optiboot blinks, PB3 SER
; and PB0 RCLK. A MAX7219 on the same clock and data has LOAD on PB2. The sketch latches once
; before it shifts a bit, as LedControl raises CS, then shifts 0xA5 and latches again. A byte in
; SRAM, which a reset with power keeps, tells the first run from the ones after a reset.
; With PB1 high, a run after a reset leaves SER an input with no pull-up. With PB4 high, the first
; run does, sends a byte with the SPI hardware and then waits for a reset without a latch.
; Data-space addresses, DS40002061B Table 31-1.
#define PINB 0x23
#define DDRB 0x24
#define PORTB 0x25
#define SPCR 0x4C
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
#define MARK 0x0100
.section .text
.global main
main:
lds r20,MARK
ldi r16,0xA5
sts MARK,r16
cpi r20,0xA5
breq again
sbic IO(PINB),4
rjmp lost
sbi IO(DDRB),3
rjmp shift
again:
sbis IO(PINB),1
sbi IO(DDRB),3
shift:
rcall latch
sbi IO(DDRB),5
ldi r18,8
1: sbrc r16,7
sbi IO(PORTB),3
sbrs r16,7
cbi IO(PORTB),3
sbi IO(PORTB),5
cbi IO(PORTB),5
lsl r16
dec r18
brne 1b
cbi IO(PORTB),3
rcall latch
2: rjmp 2b
lost:
sbi IO(DDRB),2          ; SS, which the SPI master needs held
sbi IO(DDRB),5
ldi r17,0x50            ; SPE and MSTR
out IO(SPCR),r17
out IO(SPDR),r16
3: rjmp 3b
latch:
sbi IO(DDRB),0
sbi IO(DDRB),2
sbi IO(PORTB),0
sbi IO(PORTB),2
cbi IO(PORTB),0
cbi IO(PORTB),2
ret
