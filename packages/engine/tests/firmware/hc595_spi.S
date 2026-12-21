; A sketch drives a 74HC595 through the SPI hardware, as SPI.transfer does: PB5 is SCK on
; SRCLK, PB3 MOSI on SER and PB0 RCLK, with PB2, SS, an output so the module stays master, PD2
; SRCLR high and PD3 OE low. As SPI.begin does, it starts the module before SCK and MOSI
; become outputs. Then it sends 0x01, 0x02 and on to 0x80, and again from 0x01, each byte
; between a fall and a rise of RCLK, about 100 us apart.
; Data-space addresses, DS40002061B Table 31-1.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),0         ; RCLK high
sbi IO(PORTB),2         ; SS high
sbi IO(PORTD),2         ; SRCLR high
ldi r16,0x0C            ; PD2 and PD3 out, OE low
out IO(DDRD),r16
ldi r16,0x05            ; PB0 and PB2 out
out IO(DDRB),r16
ldi r16,0x50            ; SPE and MSTR, SCK at a quarter of the clock
out IO(SPCR),r16
ldi r16,0x2D            ; then SCK and MOSI out too
out IO(DDRB),r16
0: ldi r17,0x01
1: cbi IO(PORTB),0
out IO(SPDR),r17
2: in r16,IO(SPSR)
sbrs r16,7
rjmp 2b
sbi IO(PORTB),0
rcall wait
lsl r17
brne 1b
rjmp 0b
; About 100 us at 16 MHz.
wait:
ldi r25,2
1: ldi r24,255
2: dec r24
brne 2b
dec r25
brne 1b
ret
