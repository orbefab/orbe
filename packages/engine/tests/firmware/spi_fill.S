; An SPI master in mode 0 at fosc/2 fills a 240 x 240 RGB565 display with PB2 as CS and PB1 as
; DC: the memory write 0x2C with DC low, then 115,200 pixel bytes with DC high in one CS
; window, as 225 runs of 512. It then raises CS and PB0, and holds. Data-space addresses,
; DS40002061B Table 31-1, and SPCR and SPSR bits, section 19.5.
#define DDRB 0x24
#define PORTB 0x25
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; CS, PB2, high
ldi r16,0x2F            ; PB0 done, PB1 DC, PB2 CS, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
ldi r16,0x01            ; SPI2X
out IO(SPSR),r16
cbi IO(PORTB),2
cbi IO(PORTB),1
ldi r16,0x2C
out IO(SPDR),r16
1: in r17,IO(SPSR)
sbrs r17,7
rjmp 1b
sbi IO(PORTB),1
ldi r20,225
2: ldi r24,0x00         ; 512
ldi r25,0x02
3: out IO(SPDR),r24
4: in r17,IO(SPSR)
sbrs r17,7
rjmp 4b
sbiw r24,1
brne 3b
dec r20
brne 2b
sbi IO(PORTB),2
sbi IO(PORTB),0
5: rjmp 5b
